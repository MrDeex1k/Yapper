package httpapi

import (
	"encoding/json/v2"
	"testing"

	"github.com/MrDeex1k/Yapper/server/internal/community"
)

func TestReactionRequests(t *testing.T) {
	f := newAttachmentFixture(t)
	author, reader := f.guest("author"), f.guest("reader")
	message := f.send(author, "hello")
	messages := "/api/v1/channels/" + f.channel + "/messages/"
	path := messages + message.ID + "/reactions"

	for _, body := range []string{`{"emoji":"🍌","active":true}`, `{"emoji":"👍"}`, `{"emoji":"❤","active":true}`, `{"active":true}`} {
		f.post(path, reader, body, 400, "invalid_request")
	}
	f.post(messages+"nope/reactions", reader, `{"emoji":"👍","active":true}`, 400, "invalid_request")
	for range 2 {
		f.post(path, reader, `{"emoji":"❤️","active":true}`, 200, "")
	}
	_, data := f.do(f.request("GET", "/api/v1/channels/"+f.channel+"/timeline", author, nil))
	var page community.HistoryPage
	if err := json.Unmarshal(data, &page); err != nil {
		t.Fatal(err)
	}
	got := page.Messages[len(page.Messages)-1].Reactions
	if len(got) != 1 || got[0].Emoji != "❤️" || len(got[0].Participants) != 1 || got[0].Participants[0].Nickname != "reader" {
		t.Fatalf("reactions=%+v", got)
	}
	f.post(messages+message.ID+"/edit", author, `{"body":"edited","bodyRevision":0}`, 200, "")

	// The allowance belongs to one participant.
	for range reactionBurst - 7 {
		f.post(path, reader, `{"emoji":"👍","active":true}`, 200, "")
	}
	f.post(path, reader, `{"emoji":"👍","active":false}`, 429, "try_later")
	f.post(path, author, `{"emoji":"👍","active":true}`, 200, "")
}
