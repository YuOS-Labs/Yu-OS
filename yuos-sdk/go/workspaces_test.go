package yuossdk

import (
	"encoding/json"
	"os"
	"strings"
	"testing"
)

func TestEncodeWorkspaceOfferValidatesPathsAndObjects(t *testing.T) {
	payload, err := EncodeWorkspaceOffer(
		"yuos-mail",
		[]string{"/home/u/brief.md"},
		[]ObjectRef{{AppId: "email", ObjectType: "mail-message", ObjectId: "msg/7"}},
	)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if payload["intent"] != "workspace_share" || payload["app"] != "yuos-mail" {
		t.Fatalf("unexpected payload: %v", payload)
	}
	objs, _ := payload["objects"].([]string)
	if len(objs) != 1 || objs[0] != "app://email/mail-message?id=msg%2F7" {
		t.Fatalf("unexpected objects: %v", objs)
	}
	if _, err := EncodeWorkspaceOffer("yuos-mail", nil, nil); err == nil {
		t.Fatal("expected empty offer to fail")
	}
	if _, err := EncodeWorkspaceOffer("yuos-files", []string{"relative/path"}, nil); err == nil {
		t.Fatal("expected relative path to fail")
	}
}

func TestShareWorkspaceObjectUsesStdinTransport(t *testing.T) {
	viewJSON := `{"schema":1,"workspace":{"id":"w1","name":"Launch","description":"","context":"","state":"active","revision":4,"created_at":"t","updated_at":"t"},"notes":[],"tags":[],"objects":[],"activity_ids":[]}`
	bin, argv := fakeYu(t, wireSuccess(viewJSON), 0)
	captured := bin + ".stdin"
	script := "#!/bin/sh\nprintf '%s\\n' \"$@\" > " + argv +
		"\ncat >> " + captured + "\necho >> " + captured +
		"\nprintf '%s\\n' '" + wireSuccess(viewJSON) + "'\n"
	if err := os.WriteFile(bin, []byte(script), 0o755); err != nil {
		t.Fatal(err)
	}
	withCos(t, bin, nil, func() {
		_, err := ShareWorkspaceObject("w1", ObjectRef{
			AppId:      "calendar",
			ObjectType: "local-event",
			ObjectId:   "ev-1",
		})
		if err != nil {
			t.Fatalf("ShareWorkspaceObject failed: %v", err)
		}
	})
	linesBytes, err := os.ReadFile(captured)
	if err != nil {
		t.Fatal(err)
	}
	lines := strings.Split(strings.TrimSpace(string(linesBytes)), "\n")
	var last map[string]any
	if err := json.Unmarshal([]byte(lines[len(lines)-1]), &last); err != nil {
		t.Fatal(err)
	}
	change, _ := last["change"].(map[string]any)
	if change["action"] != "attach_object" || change["expected_revision"] != float64(4) {
		t.Fatalf("unexpected change payload: %v", last)
	}
	if got := strings.Join(readArgv(t, argv), " "); strings.Contains(got, "ev-1") {
		t.Fatalf("object payload leaked into argv: %s", got)
	}
}
