package httpapi

import (
	"encoding/json"
	"time"
)

// The Event schema in packages/api/openapi.json describes everything in this file.
type event struct {
	Version int    `json:"version"`
	Type    string `json:"type"`
	Payload any    `json:"payload,omitempty"`
}

type readyPayload struct {
	Reconcile bool `json:"reconcile"`
	Heartbeat int  `json:"heartbeat"`
}

type messagesChangedPayload struct {
	ChannelID string `json:"channelId"`
}

type channelReadPayload struct {
	ChannelID string `json:"channelId"`
	Sequence  int64  `json:"sequence"`
}

func encodeEvent(kind string, payload any) ([]byte, error) {
	return json.Marshal(event{Version: 1, Type: kind, Payload: payload})
}

func readyEvent() []byte {
	data, _ := encodeEvent("ready", readyPayload{Reconcile: true, Heartbeat: int(heartbeatInterval / time.Second)})
	return data
}

var heartbeat, _ = encodeEvent("heartbeat", nil)
