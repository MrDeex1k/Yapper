package media

import (
	"context"
	"time"

	"github.com/livekit/protocol/livekit"
	lksdk "github.com/livekit/server-sdk-go/v2"
)

const (
	announceTimeout  = 30 * time.Second
	announceInterval = 50 * time.Millisecond
)

// announce makes LiveKit tell the room about a participant at once.
//
// LiveKit sends the joins and departures of participants who publish nothing in batches
// every 3 seconds, and that interval is not configurable. It broadcasts a permission
// change immediately. When the participant may publish and its publishing transport is
// connected, the change also marks it as a publisher, whose departure is not batched.
//
// The change needs a difference to take effect, so it flips the permission to receive
// metrics, which no client uses. It flips rather than sets it because LiveKit puts the
// result in a refreshed token, which a client can join with again. Everything else is what
// LiveKit already holds for this identity: moderation replaces the identity rather than its
// permissions, so nothing is given back.
func announce(ctx context.Context, room *lksdk.RoomServiceClient, channel, identity string) error {
	ticker := time.NewTicker(announceInterval)
	defer ticker.Stop()
	for {
		participant, err := room.GetParticipant(ctx, &livekit.RoomParticipantIdentity{Room: channel, Identity: identity})
		if err != nil {
			// The signaling upgrade can finish before LiveKit registers the participant.
			if !notFound(err) {
				return err
			}
		} else if participant.State == livekit.ParticipantInfo_ACTIVE {
			permission := participant.Permission
			// LiveKit does not batch publishers. A resumed connection usually is one already.
			if permission == nil || participant.IsPublisher {
				return nil
			}
			permission.CanSubscribeMetrics = !permission.CanSubscribeMetrics
			_, err = room.UpdateParticipant(ctx, &livekit.UpdateParticipantRequest{Room: channel, Identity: identity, Permission: permission})
			return err
		}
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-ticker.C:
		}
	}
}
