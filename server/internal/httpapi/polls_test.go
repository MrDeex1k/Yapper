package httpapi

import (
	"encoding/json/v2"
	"fmt"
	"strings"
	"testing"
	"uuid"

	"github.com/MrDeex1k/Yapper/server/internal/community"
)

func pollBody(t *testing.T, question string, options ...string) string {
	t.Helper()
	body, err := json.Marshal(map[string]any{"requestId": uuid.New().String(), "question": question, "options": options})
	if err != nil {
		t.Fatal(err)
	}
	return string(body)
}

func TestPollRequests(t *testing.T) {
	f := newAttachmentFixture(t)
	author, reader := f.guest("author"), f.guest("reader")
	polls := "/api/v1/channels/" + f.channel + "/polls"
	many := make([]string, 11)
	for i := range many {
		many[i] = fmt.Sprintf("%d%s", i%10, strings.Repeat("ż", 79))
	}
	many[10] = "last"

	for _, body := range []string{
		pollBody(t, "", "a", "b"),
		pollBody(t, strings.Repeat("ż", 201), "a", "b"),
		pollBody(t, "two\nlines", "a", "b"),
		pollBody(t, "two\u2028lines", "a", "b"),
		pollBody(t, "Question", "a\u2029b", "c"),
		pollBody(t, "Question", "a\nb", "c"),
		pollBody(t, "Question", "a\tb", "c"),
		pollBody(t, "Question", "a"),
		pollBody(t, "Question", many...),
		pollBody(t, "Question", "a", ""),
		pollBody(t, "Question", "a", " b"),
		pollBody(t, "Question", "a", strings.Repeat("ż", 81)),
		pollBody(t, "Question", "Tak", "tak"),
		`{"requestId":"nope","question":"Question","options":["a","b"]}`,
	} {
		f.post(polls, author, body, 400, "invalid_message")
	}
	f.post(polls, "", pollBody(t, "Question", "a", "b"), 403, "access_denied")

	var poll community.Message
	if err := json.Unmarshal(f.post(polls, author, pollBody(t, strings.Repeat("ż", 200), many[:10]...), 200, ""), &poll); err != nil {
		t.Fatal(err)
	}
	if poll.Poll == nil || len(poll.Poll.Options) != 10 || poll.Poll.Options[9].Text != many[9] {
		t.Fatalf("poll=%+v", poll.Poll)
	}
	path := "/api/v1/channels/" + f.channel + "/messages/" + poll.ID
	f.post(path+"/edit", author, `{"body":"other","bodyRevision":0}`, 400, "invalid_message")

	// Every request below but the unauthorized one takes from the reader's allowance.
	votes := path + "/votes"
	invalid := []string{`{"option":0}`, `{"active":true}`, `{"option":-1,"active":true}`, `{"option":10,"active":true}`}
	for _, body := range invalid {
		f.post(votes, reader, body, 400, "invalid_request")
	}
	f.post(votes, "", `{"option":0,"active":true}`, 403, "access_denied")
	plain := f.send(author, "hello")
	f.post("/api/v1/channels/"+f.channel+"/messages/"+plain.ID+"/votes", author, `{"option":0,"active":true}`, 400, "invalid_request")
	var revision int64
	for range voteBurst - len(invalid) {
		var result struct {
			Saved    bool  `json:"saved"`
			Revision int64 `json:"revision"`
		}
		if err := json.Unmarshal(f.post(votes, reader, `{"option":9,"active":true}`, 200, ""), &result); err != nil || !result.Saved || result.Revision <= poll.Revision || revision != 0 && result.Revision != revision {
			t.Fatalf("vote reply: %+v, %v", result, err)
		}
		revision = result.Revision
	}
	f.post(votes, reader, `{"option":9,"active":false}`, 429, "try_later")
	f.post(path+"/reactions", reader, `{"emoji":"👍","active":true}`, 200, "")

	f.post(path+"/close", reader, `{}`, 403, "access_denied")
	f.post(path+"/close", author, `{}`, 200, "")
	f.post(path+"/close", author, `{}`, 200, "")
	f.post(votes, author, `{"option":0,"active":true}`, 409, "poll_closed")
}

func TestPollDuplicateOptions(t *testing.T) {
	for _, pair := range [][]string{{"İ", "i"}, {"ΟΣ", "οσ"}, {"ς", "σ"}, {"Cafe\u0301", "CAFÉ"}} {
		if validOptions(pair) {
			t.Errorf("accepted duplicates %q", pair)
		}
	}
}
