package media

import (
	"context"
	"errors"
	"sync"
	"time"

	"github.com/livekit/protocol/livekit"
	lksdk "github.com/livekit/server-sdk-go/v2"
	"github.com/twitchtv/twirp"
)

// removalInterval is how often a removal checks whether the participant is already gone.
const removalInterval = 50 * time.Millisecond

// removeParticipant returns once LiveKit no longer holds the participant.
//
// LiveKit removes a participant by itself when its signaling ends before media connects,
// or when the client hangs up. A removal request that arrives during that cleanup gets no
// answer: the participant's request handler is already gone while the participant is still
// listed. The call then hangs for 3 seconds or longer although the participant disappears
// within milliseconds, so its absence settles the removal too.
func removeParticipant(ctx context.Context, room *lksdk.RoomServiceClient, channel, identity string) error {
	participant := &livekit.RoomParticipantIdentity{Room: channel, Identity: identity}
	ctx, cancel := context.WithCancel(ctx)
	var request sync.WaitGroup
	defer request.Wait()
	defer cancel()
	answer := make(chan error, 1)
	request.Go(func() {
		_, err := room.RemoveParticipant(ctx, participant)
		answer <- err
	})
	ticker := time.NewTicker(removalInterval)
	defer ticker.Stop()
	for {
		select {
		case err := <-answer:
			if notFound(err) {
				return nil
			}
			return err
		case <-ticker.C:
			if _, err := room.GetParticipant(ctx, participant); notFound(err) {
				return nil
			}
		}
	}
}

func notFound(err error) bool {
	problem, ok := errors.AsType[twirp.Error](err)
	return ok && problem.Code() == twirp.NotFound
}
