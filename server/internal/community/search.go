package community

import (
	"cmp"
	"context"
	"errors"
	"fmt"
	"maps"
	"slices"
	"strings"
	"time"
	"unicode"
	"unicode/utf8"

	"github.com/jackc/pgx/v5"
	"github.com/rivo/uniseg"
	"golang.org/x/text/unicode/norm"
)

var ErrInvalidQuery = errors.New("invalid search query")
var errSearch = errors.New("message search unavailable")

// A small ordered probe avoids a full GIN scan for common words. See the measured
// comparison with 256 rows in docs/evidence/message-search.md.
const searchProbeSize = 2000

type Segment struct {
	Text  string `json:"text"`
	Match bool   `json:"match"`
}
type SearchResult struct {
	MessageID string    `json:"messageId"`
	Sequence  int64     `json:"sequence"`
	ChannelID string    `json:"channelId"`
	AuthorID  string    `json:"authorId"`
	Nickname  string    `json:"nickname"`
	CreatedAt time.Time `json:"createdAt"`
	Excerpt   []Segment `json:"excerpt"`
	FileName  []Segment `json:"fileName,omitempty"`
}
type SearchPage struct {
	Results []SearchResult `json:"results"`
	Before  int64          `json:"before"`
}

func foldSearch(text string) string {
	return strings.Map(func(r rune) rune {
		switch r {
		case 'Ą', 'ą':
			return 'a'
		case 'Ć', 'ć':
			return 'c'
		case 'Ę', 'ę':
			return 'e'
		case 'Ł', 'ł':
			return 'l'
		case 'Ń', 'ń':
			return 'n'
		case 'Ó', 'ó':
			return 'o'
		case 'Ś', 'ś':
			return 's'
		case 'Ź', 'ź', 'Ż', 'ż':
			return 'z'
		default:
			return unicode.ToLower(r)
		}
	}, norm.NFC.String(text))
}
func searchWords(query string) ([]string, error) {
	// PostgreSQL text cannot hold a zero byte.
	if !utf8.ValidString(query) || strings.ContainsRune(query, 0) || utf8.RuneCountInString(query) < 3 || utf8.RuneCountInString(query) > 100 {
		return nil, ErrInvalidQuery
	}
	words := strings.Fields(foldSearch(query))
	if len(words) > 8 {
		return nil, ErrInvalidQuery
	}
	unique := make([]string, 0, len(words))
	eligible := false
	for _, word := range words {
		if !slices.Contains(unique, word) {
			unique = append(unique, word)
		}
		run := 0
		for _, r := range word {
			if unicode.IsLetter(r) || unicode.IsDigit(r) {
				run++
				eligible = eligible || run >= 3
			} else {
				run = 0
			}
		}
	}
	if !eligible {
		return nil, ErrInvalidQuery
	}
	return unique, nil
}

// SearchMessages reads both sources in one snapshot. Each source yields unique messages,
// so 26 from each suffice to determine the next cursor after the merged 25.
func (s *Store) SearchMessages(ctx context.Context, query, channel string, before int64) (SearchPage, error) {
	return s.searchMessages(ctx, query, channel, before, searchProbeSize)
}

type searchCandidate struct {
	SearchResult
	body string
	file *string
}

const searchPageSize = 25
const fileProbeSize = 512

func (s *Store) searchMessages(ctx context.Context, query, channel string, before int64, probeSize int) (SearchPage, error) {
	page := SearchPage{Results: []SearchResult{}}
	words, err := searchWords(query)
	if err != nil || before < 0 {
		return page, ErrInvalidQuery
	}
	merged := map[int64]searchCandidate{}
	err = pgx.BeginTxFunc(ctx, s.Pool, pgx.TxOptions{IsoLevel: pgx.RepeatableRead, AccessMode: pgx.ReadOnly}, func(tx pgx.Tx) error {
		var floor int64
		for _, files := range []bool{false, true} {
			read := func(probe int) ([]searchCandidate, error) {
				sql, args := messageSearchSQL(words, channel, before, floor, files, probe)
				// A cached generic plan can scan the entire channel for an absent term.
				args = append([]any{pgx.QueryExecModeExec}, args...)
				rows, err := tx.Query(ctx, sql, args...)
				if err != nil {
					return nil, err
				}
				return pgx.CollectRows(rows, func(row pgx.CollectableRow) (searchCandidate, error) {
					var r searchCandidate
					err := row.Scan(&r.MessageID, &r.Sequence, &r.ChannelID, &r.AuthorID, &r.Nickname, &r.CreatedAt, &r.body, &r.file)
					return r, err
				})
			}
			probe := probeSize
			if files {
				probe = min(probe, fileProbeSize)
				if floor != 0 {
					probe = 0
				}
			}
			var results []searchCandidate
			var err error
			if probe > 0 {
				results, err = read(probe)
			}
			if err == nil && len(results) <= searchPageSize {
				results, err = read(0)
			}
			if err != nil {
				return err
			}
			// A 26th text hit guarantees another page. Older file hits cannot
			// enter this page, but the last visible text hit may also match a file.
			if !files && probeSize > 0 && len(results) > searchPageSize {
				floor = results[searchPageSize-1].Sequence
			}
			for _, r := range results {
				// Files are read last and carry the same body in this snapshot.
				merged[r.Sequence] = r
			}
		}
		return nil
	})
	// PostgreSQL errors may carry bind values in Detail. Do not expose them to logging.
	if err != nil {
		return page, errSearch
	}
	candidates := slices.SortedFunc(maps.Values(merged), func(a, b searchCandidate) int { return cmp.Compare(b.Sequence, a.Sequence) })
	if len(candidates) > searchPageSize {
		candidates = candidates[:searchPageSize]
		page.Before = candidates[searchPageSize-1].Sequence
	}
	for _, r := range candidates {
		r.Excerpt = searchSegments(r.body, words, 160)
		if r.file != nil {
			r.FileName = searchSegments(*r.file, words, 0)
		}
		page.Results = append(page.Results, r.SearchResult)
	}
	return page, nil
}

func searchSegments(text string, words []string, limit int) []Segment {
	text = norm.NFC.String(text)
	text = strings.NewReplacer("\r", " ", "\n", " ").Replace(text)
	runes := []rune(text)
	if len(runes) == 0 {
		return []Segment{}
	}
	folded := []rune(foldSearch(text))
	marked := make([]bool, len(runes))
	first := len(runes)
	for _, word := range words {
		needle := []rune(word)
		for i := 0; i+len(needle) <= len(folded); i++ {
			if slices.Equal(folded[i:i+len(needle)], needle) {
				first = min(first, i)
				for j := i; j < i+len(needle); j++ {
					marked[j] = true
				}
			}
		}
	}
	start, end := 0, len(runes)
	boundaries := make([]bool, len(runes)+1)
	boundaries[0] = true
	graphemes := uniseg.NewGraphemes(text)
	offset := 0
	for graphemes.Next() {
		offset += len(graphemes.Runes())
		boundaries[offset] = true
	}
	boundary := func(i int) bool { return boundaries[i] }
	// Expand highlighting to whole clusters as well as cutting only at boundaries.
	for i := 0; i < len(runes); {
		j := i + 1
		for !boundary(j) {
			j++
		}
		matched := slices.Contains(marked[i:j], true)
		for k := i; k < j; k++ {
			marked[k] = matched
		}
		i = j
	}
	if limit > 0 && end > limit {
		if first < len(runes) {
			start = max(0, first-50)
		}
		for start > 0 && !boundary(start) {
			start--
		}
		end = min(len(runes), start+limit)
		for end > start && !boundary(end) {
			end--
		}
		if end == start {
			end = min(len(runes), start+limit)
		}
	}
	segments := []Segment{}
	if start > 0 {
		segments = append(segments, Segment{Text: "…"})
	}
	for i := start; i < end; {
		j := i + 1
		for j < end && (marked[j] == marked[i] || !boundary(j)) {
			j++
		}
		segments = append(segments, Segment{Text: string(runes[i:j]), Match: marked[i]})
		i = j
	}
	if end < len(runes) {
		segments = append(segments, Segment{Text: "…"})
	}
	return segments
}

// Keep sequence and channel bounds inside the ordered probe.
// When probe > 0, a bounded, ordered index read keeps the text predicate outside the
// scan; if it yields fewer than 26 matches, the complete GIN query supplies the result.
func messageSearchSQL(words []string, channel string, before, floor int64, files bool, probe int) (string, []any) {
	args := []any{}
	bound := func(value any) string { args = append(args, value); return fmt.Sprintf("$%d", len(args)) }
	var channelArg, beforeArg string
	where := "m.body IS NOT NULL"
	if channel != "" {
		channelArg = bound(channel)
		where += " AND m.channel_id=" + channelArg
	}
	if before != 0 {
		beforeArg = bound(before)
		where += " AND m.sequence<" + beforeArg
	}
	source := "m.body"
	if files {
		source = "a.name"
	}
	if floor != 0 {
		where += " AND m.sequence>=" + bound(floor)
	}
	escape := strings.NewReplacer(`\`, `\\`, "%", `\%`, "_", `\_`)
	var matches string
	for _, word := range words {
		matches += " AND search_text(" + source + ") LIKE " + bound("%"+escape.Replace(word)+"%") + ` ESCAPE '\'`
	}
	name, distinct, join, order := "NULL::text", "", "", "m.sequence DESC"
	switch {
	case !files:
		where += matches
	case probe > 0:
		// Read only the probed messages' files, in the same order as DISTINCT ON.
		name = "a.name"
		join = " JOIN LATERAL (SELECT a.name FROM attachments a WHERE a.message_id=m.id" + matches + " ORDER BY a.position,a.id LIMIT 1) a ON true"
	default:
		name = "a.name"
		distinct = "DISTINCT ON(m.sequence) "
		join = " JOIN attachments a ON a.message_id=m.id"
		order += ",a.position,a.id"
		where += " AND a.message_id IS NOT NULL" + matches
	}
	from := messageRows
	if probe > 0 {
		probeWhere := "body IS NOT NULL"
		if channelArg != "" {
			probeWhere += " AND channel_id=" + channelArg
		}
		if beforeArg != "" {
			probeWhere += " AND sequence<" + beforeArg
		}
		probeFrom := fmt.Sprintf("FROM (SELECT * FROM messages WHERE %s ORDER BY sequence DESC LIMIT %d) m", probeWhere, probe)
		from = strings.Replace(from, "FROM messages m", probeFrom, 1)
	}
	return "SELECT " + distinct + "m.id::text,m.sequence,m.channel_id::text,m.author_id::text,p.nickname,m.created_at,m.body," + name + from + join + " JOIN channels c ON c.id=m.channel_id WHERE " + where + " ORDER BY " + order + fmt.Sprintf(" LIMIT %d", searchPageSize+1), args
}
