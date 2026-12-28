package httpapi

import "testing"

func TestTimelineRejectsMixedCursors(t *testing.T) {
	f := newAttachmentFixture(t)
	guest := f.guest("reader")
	for _, query := range []string{"before=1&after=2", "before=0&around=1", "after=1&around=2", "before=0&after=0", "around=1&around=2", "after=0", "around=0", "after=-1", "around=invalid"} {
		res, data := f.do(f.request("GET", "/api/v1/channels/"+f.channel+"/timeline?"+query, guest, nil))
		f.expect(res, data, 400, "invalid_request")
	}
}
