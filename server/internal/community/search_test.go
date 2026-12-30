package community

import (
	"errors"
	"reflect"
	"strings"
	"testing"
	"unicode/utf8"
	"uuid"
)

func searchFixture(t *testing.T) (*Store, Participant, string) {
	t.Helper()
	s, p := configuredStore(t)
	channels, err := s.Channels(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	for _, c := range channels {
		if c.Kind == "text" {
			return s, p, c.ID
		}
	}
	t.Fatal("no text channel")
	return nil, Participant{}, ""
}
func searchSend(t *testing.T, s *Store, p Participant, c, body string) Message {
	t.Helper()
	m, _, err := s.Send(t.Context(), p.ID, c, uuid.New().String(), body, nil)
	if err != nil {
		t.Fatal(err)
	}
	return m
}
func searchCount(t *testing.T, s *Store, q, c string, n int) SearchPage {
	t.Helper()
	page, err := s.SearchMessages(t.Context(), q, c, 0)
	if err != nil || len(page.Results) != n {
		t.Fatalf("search count=%d want=%d err=%v", len(page.Results), n, err)
	}
	return page
}
func TestSearchFoldsPolishText(t *testing.T) {
	s, p, c := searchFixture(t)
	searchSend(t, s, p, c, "Nowego kanału")
	searchSend(t, s, p, c, "kanał głosowy")
	for _, q := range []string{"kanal", "KANAŁ", "kanał"} {
		searchCount(t, s, q, c, 2)
	}
	searchCount(t, s, "glosowy kanal", c, 1)
	for _, text := range []string{"ĄĆĘŁŃÓŚŹŻąćęłńóśźż", "ПРИВЕТ", "İΣẞ", "o\u0301"} {
		var folded string
		if err := s.Pool.QueryRow(t.Context(), "SELECT search_text($1)", text).Scan(&folded); err != nil {
			t.Fatal(err)
		}
		if folded != foldSearch(text) {
			t.Fatalf("fold mismatch %q SQL=%q Go=%q", text, folded, foldSearch(text))
		}
	}
}
func TestSearchFindsPollQuestions(t *testing.T) {
	s, p, c := searchFixture(t)
	if _, _, err := s.SendPoll(t.Context(), p.ID, c, uuid.New().String(), "Gdzie na pizzę?", []string{"Restauracja", "Dom"}); err != nil {
		t.Fatal(err)
	}
	searchCount(t, s, "pizz", c, 1)
	searchCount(t, s, "restauracja", c, 0)
}
func TestSearchTreatsWildcardsLiterally(t *testing.T) {
	s, p, c := searchFixture(t)
	for _, body := range []string{"100% pewne", "1000 osób", "abc_d", "abcxd", `abc\def`, "abcdef"} {
		searchSend(t, s, p, c, body)
	}
	for _, q := range []string{"100%", "abc_d", `abc\def`} {
		searchCount(t, s, q, c, 1)
	}
}
func searchFile(t *testing.T, s *Store, p Participant, m Message, name string) {
	t.Helper()
	_, err := s.Pool.Exec(t.Context(), `INSERT INTO attachments(id,uploader_id,message_id,name,size,uploaded_at,sha256) VALUES($1,$2,$3,$4,0,now(),'x')`, uuid.New().String(), p.ID, func() any {
		if m.ID == "" {
			return nil
		}
		return m.ID
	}(), name)
	if err != nil {
		t.Fatal(err)
	}
}
func TestSearchFindsFileNames(t *testing.T) {
	s, p, c := searchFixture(t)
	m := searchSend(t, s, p, c, "")
	searchFile(t, s, p, m, "Raport-o\u0301.pdf")
	searchFile(t, s, p, m, "raport.doc")
	page := searchCount(t, s, "raport", c, 1)
	if len(page.Results[0].FileName) == 0 || len(page.Results[0].Excerpt) != 0 {
		t.Fatal("missing file excerpt")
	}
	searchCount(t, s, "raport ó", c, 1)
	searchCount(t, s, "raport o", c, 1)
	m = searchSend(t, s, p, c, "splitword")
	searchFile(t, s, p, m, "filename.pdf")
	searchCount(t, s, "splitword filename", c, 0)
	searchCount(t, s, "raport", uuid.New().String(), 0)
}
func TestSearchHidesRemovedContent(t *testing.T) {
	s, p, c := searchFixture(t)
	m := searchSend(t, s, p, c, "oldword")
	if _, err := s.EditMessage(t.Context(), p.ID, c, m.ID, "newword", 0); err != nil {
		t.Fatal(err)
	}
	searchCount(t, s, "oldword", c, 0)
	if _, err := s.ArchiveChannel(t.Context(), p.ID, c); err != nil {
		t.Fatal(err)
	}
	searchCount(t, s, "newword", c, 1)
	if _, err := s.DeleteMessage(t.Context(), p.ID, c, m.ID); err != nil {
		t.Fatal(err)
	}
	searchCount(t, s, "newword", c, 0)
	// A detached upload is never searchable.
	searchFile(t, s, p, Message{}, "detachedword")
	searchCount(t, s, "detachedword", "", 0)
}
func TestSearchPages(t *testing.T) {
	s, p, c := searchFixture(t)
	for range 60 {
		m := searchSend(t, s, p, c, "pagingword")
		searchFile(t, s, p, m, "pagingword.pdf")
		searchFile(t, s, p, m, "pagingword.txt")
	}
	var before int64
	seen := map[string]bool{}
	for i, n := range []int{25, 25, 10} {
		page, err := s.SearchMessages(t.Context(), "pagingword", "", before)
		if err != nil || len(page.Results) != n {
			t.Fatalf("page=%d len=%d err=%v", i, len(page.Results), err)
		}
		for _, r := range page.Results {
			if seen[r.MessageID] {
				t.Fatal("repeat")
			}
			seen[r.MessageID] = true
			if len(r.FileName) == 0 {
				t.Fatal("merged file missing")
			}
		}
		before = page.Before
		if i == 0 {
			searchSend(t, s, p, c, "pagingword")
		}
	}
	if before != 0 || len(seen) != 60 {
		t.Fatal("wrong final cursor")
	}
}
func TestSearchRejectsQueries(t *testing.T) {
	// A nil pool proves invalid input never reaches the database.
	s := &Store{}
	for _, q := range []string{"ab", "a b c", "+++", "abc\x00def", strings.Repeat("a", 101), "one two tri fou fiv six sev eig nin"} {
		if _, err := s.SearchMessages(t.Context(), q, "", 0); !errors.Is(err, ErrInvalidQuery) {
			t.Fatalf("invalid query accepted: %v", err)
		}
	}
}
func TestSearchExcerpt(t *testing.T) {
	s, p, c := searchFixture(t)
	searchSend(t, s, p, c, strings.Repeat("x", 1890)+" o\u0301 kanału\n"+strings.Repeat("q\u0301", 40))
	page := searchCount(t, s, "kanal", c, 1)
	var joined string
	matched := false
	for _, seg := range page.Results[0].Excerpt {
		joined += seg.Text
		if seg.Match {
			matched = true
			if seg.Text != "kanał" {
				t.Fatalf("original spelling lost: %q", seg.Text)
			}
		}
	}
	if !matched || strings.Contains(joined, "\n") || utf8.RuneCountInString(strings.Trim(joined, "…")) > 160 || strings.Contains(joined, "o\u0301") {
		t.Fatalf("bad excerpt %q", joined)
	}
}

func TestSearchExpiryAndDeletedChannel(t *testing.T) {
	s, p, c := searchFixture(t)
	m := searchSend(t, s, p, c, "expiryword")
	if _, err := s.Pool.Exec(t.Context(), "UPDATE messages SET created_at=now()-interval '2 days' WHERE id=$1", m.ID); err != nil {
		t.Fatal(err)
	}
	if err := s.SetMessageRetention(t.Context(), p.ID, 1); err != nil {
		t.Fatal(err)
	}
	if _, err := s.ExpireMessages(t.Context()); err != nil {
		t.Fatal(err)
	}
	searchCount(t, s, "expiryword", c, 0)
	searchSend(t, s, p, c, "deletedchannelword")
	if _, err := s.Pool.Exec(t.Context(), "DELETE FROM channels WHERE id=$1", c); err != nil {
		t.Fatal(err)
	}
	searchCount(t, s, "deletedchannelword", c, 0)
	searchCount(t, s, "deletedchannelword", "", 0)
}
func TestSearchMixedSourcesPageBoundary(t *testing.T) {
	s, p, c := searchFixture(t)
	for i := range 80 {
		body := "other"
		if i%3 != 0 {
			body = "mixedword"
		}
		m := searchSend(t, s, p, c, body)
		if i%3 != 1 {
			searchFile(t, s, p, m, "mixedword.pdf")
			searchFile(t, s, p, m, "mixedword.doc")
		}
	}
	var cursor int64
	seen := map[string]bool{}
	for {
		page, err := s.SearchMessages(t.Context(), "mixedword", c, cursor)
		if err != nil {
			t.Fatal(err)
		}
		for _, r := range page.Results {
			if seen[r.MessageID] {
				t.Fatal("duplicate")
			}
			seen[r.MessageID] = true
		}
		cursor = page.Before
		if cursor == 0 {
			break
		}
	}
	if len(seen) != 80 {
		t.Fatalf("lost merged results: %d", len(seen))
	}
}
func TestSearchGraphemeBoundaries(t *testing.T) {
	for _, cluster := range []string{"q\u0301", "👩🏽‍💻", "🇵🇱"} {
		text := strings.Repeat("x", 109) + cluster + "needle" + strings.Repeat(cluster, 60)
		for _, seg := range searchSegments(text, []string{"needle"}, 160) {
			if seg.Text != "…" && len(seg.Text) > 0 {
				first, _ := utf8.DecodeRuneInString(seg.Text)
				if first == 0x301 || first == 0x200d || first == 0x1f3fd {
					t.Fatalf("split cluster: %q", seg.Text)
				}
			}
		}
	}
	giant := "a" + strings.Repeat("\u0301", 200)
	segs := searchSegments(giant, []string{"needle"}, 160)
	if len(segs) < 2 || segs[0].Text == "…" || len(segs[0].Text) == 0 {
		t.Fatalf("empty excerpt for oversized cluster: %#v", segs)
	}
	words, err := searchWords("alpha ALPHA alpha beta")
	if err != nil || !reflect.DeepEqual(words, []string{"alpha", "beta"}) {
		t.Fatalf("unexpected deduplicated words: %#v err=%v", words, err)
	}
}

func TestSearchFileProbeAndInclusiveTextBoundary(t *testing.T) {
	s, p, c := searchFixture(t)
	for range 30 {
		m := searchSend(t, s, p, c, "boundaryword")
		searchFile(t, s, p, m, "fileonly boundaryword.pdf")
		searchFile(t, s, p, m, "fileonly boundaryword.doc")
	}
	for _, word := range []string{"fileonly", "boundaryword"} {
		page := searchCount(t, s, word, c, 25)
		last := page.Results[24]
		if len(last.FileName) == 0 || page.Before != last.Sequence {
			t.Fatalf("last visible hit lost its matching file or cursor: %+v", last)
		}
		full, err := s.searchMessages(t.Context(), word, c, 0, 0)
		if err != nil || !reflect.DeepEqual(page, full) {
			t.Fatalf("file selection differs for %q: %v", word, err)
		}
	}
}

func TestSearchProbeMatchesCompleteSearch(t *testing.T) {
	s, p, c := searchFixture(t)
	for i := range 2340 {
		body := "other"
		switch {
		case i < 40:
			body = "outsideword acrossword"
		case i > 2300:
			body = "insideword acrossword"
		case i > 330 && i < 360:
			body = "acrossword"
		}
		m := searchSend(t, s, p, c, body)
		if i%3 == 0 {
			searchFile(t, s, p, m, "acrossword insideword outsideword.pdf")
		}
	}
	for _, q := range []string{"insideword", "outsideword", "acrossword"} {
		for _, scope := range []string{c, ""} {
			var cursor int64
			for {
				got, err := s.SearchMessages(t.Context(), q, scope, cursor)
				if err != nil {
					t.Fatal(err)
				}
				want, err := s.searchMessages(t.Context(), q, scope, cursor, 0)
				if err != nil {
					t.Fatal(err)
				}
				if !reflect.DeepEqual(got, want) {
					t.Fatalf("probe differs for %s at %d", q, cursor)
				}
				cursor = got.Before
				if cursor == 0 {
					break
				}
			}
		}
	}
}
