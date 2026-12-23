package media

import (
	"context"
	"net/http/httptest"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/livekit/protocol/livekit"
	lksdk "github.com/livekit/server-sdk-go/v2"
	"github.com/twitchtv/twirp"
	"google.golang.org/protobuf/proto"
)

// fakeRoom answers GetParticipant with each state in turn and repeats the last one.
// Calls arrive one at a time, so it needs no lock.
type fakeRoom struct {
	livekit.RoomService
	states  []*livekit.ParticipantInfo
	updates []*livekit.UpdateParticipantRequest
}

func (f *fakeRoom) GetParticipant(context.Context, *livekit.RoomParticipantIdentity) (*livekit.ParticipantInfo, error) {
	state := f.states[0]
	if len(f.states) > 1 {
		f.states = f.states[1:]
	}
	if state == nil {
		return nil, twirp.NotFoundError("participant does not exist")
	}
	return state, nil
}

func (f *fakeRoom) UpdateParticipant(_ context.Context, request *livekit.UpdateParticipantRequest) (*livekit.ParticipantInfo, error) {
	f.updates = append(f.updates, request)
	return &livekit.ParticipantInfo{}, nil
}

func TestAnnounce(t *testing.T) {
	speaker := &livekit.ParticipantPermission{CanSubscribe: true, CanPublish: true, CanPublishSources: []livekit.TrackSource{livekit.TrackSource_MICROPHONE}}
	listener := &livekit.ParticipantPermission{CanSubscribe: true}
	announced := proto.CloneOf(speaker)
	announced.CanSubscribeMetrics = true
	at := func(state livekit.ParticipantInfo_State, permission *livekit.ParticipantPermission) *livekit.ParticipantInfo {
		return &livekit.ParticipantInfo{State: state, Permission: permission}
	}
	for _, tc := range []struct {
		name   string
		states []*livekit.ParticipantInfo
		// from is the permission expected back with only the metrics flag flipped.
		from *livekit.ParticipantPermission
	}{
		{name: "waits until the participant is active", states: []*livekit.ParticipantInfo{nil, at(livekit.ParticipantInfo_JOINED, speaker), at(livekit.ParticipantInfo_ACTIVE, speaker)}, from: speaker},
		{name: "keeps a forced mute", states: []*livekit.ParticipantInfo{at(livekit.ParticipantInfo_ACTIVE, listener)}, from: listener},
		{name: "announces a rejoin with a refreshed token", states: []*livekit.ParticipantInfo{at(livekit.ParticipantInfo_ACTIVE, announced)}, from: announced},
		{name: "skips a publisher", states: []*livekit.ParticipantInfo{{State: livekit.ParticipantInfo_ACTIVE, Permission: announced, IsPublisher: true}}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			fake := &fakeRoom{states: slices.Clone(tc.states)}
			server := httptest.NewServer(livekit.NewRoomServiceServer(fake))
			defer server.Close()
			room := lksdk.NewRoomServiceClient(server.URL, "key", strings.Repeat("s", 32))
			if err := announce(t.Context(), room, "room", "identity"); err != nil {
				t.Fatal(err)
			}
			if tc.from == nil {
				if len(fake.updates) != 0 {
					t.Fatalf("unexpected updates: %v", fake.updates)
				}
				return
			}
			permission := proto.CloneOf(tc.from)
			permission.CanSubscribeMetrics = !tc.from.CanSubscribeMetrics
			want := &livekit.UpdateParticipantRequest{Room: "room", Identity: "identity", Permission: permission}
			if len(fake.updates) != 1 || !proto.Equal(fake.updates[0], want) {
				t.Fatalf("updates=%v, want %v", fake.updates, want)
			}
		})
	}
	t.Run("stops with the connection", func(t *testing.T) {
		fake := &fakeRoom{states: []*livekit.ParticipantInfo{nil}}
		server := httptest.NewServer(livekit.NewRoomServiceServer(fake))
		defer server.Close()
		room := lksdk.NewRoomServiceClient(server.URL, "key", strings.Repeat("s", 32))
		ctx, cancel := context.WithTimeout(t.Context(), 200*time.Millisecond)
		defer cancel()
		if err := announce(ctx, room, "room", "identity"); err == nil || len(fake.updates) != 0 {
			t.Fatalf("err=%v updates=%v", err, fake.updates)
		}
	})
}
