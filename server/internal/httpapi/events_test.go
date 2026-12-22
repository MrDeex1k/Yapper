package httpapi

import (
	"encoding/json/v2"
	"os"
	"reflect"
	"testing"

	"github.com/MrDeex1k/Yapper/server/internal/community"
)

// Every client reads the same examples, so this keeps them equal to what the server sends.
func TestServerSendsTheSharedEventExamples(t *testing.T) {
	data, err := os.ReadFile("../../../packages/api/event-examples.json")
	if err != nil {
		t.Fatal(err)
	}
	var examples []struct {
		Version int            `json:"version"`
		Type    string         `json:"type"`
		Payload map[string]any `json:"payload,omitzero"`
	}
	if err := json.Unmarshal(data, &examples); err != nil {
		t.Fatal(err)
	}
	seen := map[string]bool{}
	for _, example := range examples {
		seen[example.Type] = true
		payload, _ := json.Marshal(example.Payload)
		var sent []byte
		switch example.Type {
		case "ready":
			sent = readyEvent()
		case "heartbeat":
			sent = heartbeat
		case "message.created":
			sent = encodeExample[community.CreatedMessage](t, example.Type, payload)
		case "messages.changed":
			sent = encodeExample[messagesChangedPayload](t, example.Type, payload)
		case "channel.read":
			sent = encodeExample[channelReadPayload](t, example.Type, payload)
		case "catalog.changed", "members.changed":
			sent = encodeExample[struct{}](t, example.Type, payload)
		default:
			t.Fatalf("the server does not send %s", example.Type)
		}
		var got, want any
		expected, _ := json.Marshal(example)
		if err := json.Unmarshal(sent, &got); err != nil {
			t.Fatal(err)
		}
		if err := json.Unmarshal(expected, &want); err != nil {
			t.Fatal(err)
		}
		if !reflect.DeepEqual(got, want) {
			t.Errorf("%s: sent %s, example %s", example.Type, sent, expected)
		}
	}
	if len(seen) != 7 {
		t.Fatalf("examples cover %d event types, want 7", len(seen))
	}
}

func encodeExample[T any](t *testing.T, kind string, payload []byte) []byte {
	t.Helper()
	var value T
	if err := json.Unmarshal(payload, &value, json.RejectUnknownMembers(true)); err != nil {
		t.Fatalf("%s: %v", kind, err)
	}
	data, err := encodeEvent(kind, value)
	if err != nil {
		t.Fatal(err)
	}
	return data
}
