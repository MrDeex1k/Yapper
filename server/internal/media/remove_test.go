package media

import (
	"context"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/livekit/protocol/livekit"
	lksdk "github.com/livekit/server-sdk-go/v2"
	"github.com/twitchtv/twirp"
)

// removalRoom answers RemoveParticipant with a fixed outcome, or never when it hangs.
type removalRoom struct {
	fakeRoom
	hangs  bool
	answer error
}

func (r *removalRoom) RemoveParticipant(ctx context.Context, _ *livekit.RoomParticipantIdentity) (*livekit.RemoveParticipantResponse, error) {
	if r.hangs {
		<-ctx.Done()
		return nil, ctx.Err()
	}
	return &livekit.RemoveParticipantResponse{}, r.answer
}

func TestRemoveParticipant(t *testing.T) {
	present := &livekit.ParticipantInfo{State: livekit.ParticipantInfo_JOINED}
	for _, tc := range []struct {
		name    string
		room    *removalRoom
		wantErr bool
	}{
		{name: "removed", room: &removalRoom{fakeRoom: fakeRoom{states: []*livekit.ParticipantInfo{present}}}},
		{name: "already gone", room: &removalRoom{fakeRoom: fakeRoom{states: []*livekit.ParticipantInfo{present}}, answer: twirp.NotFoundError("participant does not exist")}},
		{name: "gone while the request is unanswered", room: &removalRoom{fakeRoom: fakeRoom{states: []*livekit.ParticipantInfo{present, nil}}, hangs: true}},
		{name: "still present while the request is unanswered", room: &removalRoom{fakeRoom: fakeRoom{states: []*livekit.ParticipantInfo{present}}, hangs: true}, wantErr: true},
		{name: "rejected", room: &removalRoom{fakeRoom: fakeRoom{states: []*livekit.ParticipantInfo{present}}, answer: twirp.NewError(twirp.Unavailable, "no response from servers")}, wantErr: true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			server := httptest.NewServer(livekit.NewRoomServiceServer(tc.room))
			defer server.Close()
			room := lksdk.NewRoomServiceClient(server.URL, "key", strings.Repeat("s", 32))
			ctx, cancel := context.WithTimeout(t.Context(), time.Second)
			defer cancel()
			if err := removeParticipant(ctx, room, "room", "identity"); (err != nil) != tc.wantErr {
				t.Fatalf("err=%v, want an error: %v", err, tc.wantErr)
			}
		})
	}
}
