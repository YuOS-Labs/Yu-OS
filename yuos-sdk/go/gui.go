// Desktop GUI bootstrap for Yu OS Go apps.
//
// This is the GUI counterpart to the stable AI Chat and tool
// (Tool/Catalog) helpers. It does NOT wrap a UI toolkit: a Yu OS
// desktop app draws its own window in whatever toolkit it likes ("World
// A"). This file only hands the app the small amount of kernel context
// it receives once kernel-spawned as a GUI, plus the one privileged
// action a GUI commonly wants — summoning the agent overlay.
//
// When an app declares a `desktop` block in app.json, `yu app install`
// writes a launcher whose Exec is `yu app <id> --gui`. Activating it
// routes the launch back through the kernel, which spawns the app with
// YUOS_APP_GUI=1 and YUOS_APP_ID set, so identity/audit/consent apply to
// the GUI exactly as to the headless path.

package yuossdk

import (
	"bufio"
	"bytes"
	"context"
	"crypto/rand"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/url"
	"os"
	"os/exec"
	"strings"
	"syscall"
	"time"
)

const askYuLauncher = "/usr/local/bin/yuos-ask-launcher"
const askYuProtocol = 1
const askYuRequestLimit = 32 * 1024

func selectedFileCall(bridge, action string, request map[string]any) (any, error) {
	input, err := json.Marshal(request)
	if err != nil {
		return nil, err
	}
	response, err := yuCallJSON("GUI selected file",
		[]string{bridge, action, "--request-stdin"}, input)
	if err != nil {
		return nil, err
	}
	return response.Data, nil
}

// IsGUILaunch reports whether the bridge marked this process as an
// authenticated desktop launch.
func IsGUILaunch() bool {
	return os.Getenv("YUOS_APP_GUI") == "1"
}

// GuiContext is the kernel context handed to a desktop app at launch.
type GuiContext struct {
	// AppID is the kernel-assigned app identity (YUOS_APP_ID).
	AppID string
	// Files are paths the launcher passed (%F), decoded from
	// YUOS_ARGS_JSON. Empty when launched without file arguments.
	Files []string
}

// Context builds the GuiContext for the current GUI launch. It rejects
// missing App identity and malformed host arguments. Files defaults to
// the launcher's YUOS_ARGS_JSON array when nil.
func runPicker(mode, title, devEnv, name string) (string, error) {
	if os.Getenv("YUOS_SESSION") == "" {
		if devFile, ok := os.LookupEnv(devEnv); ok {
			return devFile, nil
		}
	}
	var rnd [16]byte
	_, _ = rand.Read(rnd[:])
	reqID := hex.EncodeToString(rnd[:])
	payload := map[string]any{"request_id": reqID, "title": title, "modal": true}
	if mode != "file" {
		payload["mode"] = mode
	}
	if name != "" {
		payload["name"] = name
	}
	if _, err := selectedFileCall("__gui-file-picker", "open", payload); err != nil {
		return "", err
	}
	for {
		raw, err := selectedFileCall("__gui-file-picker", "status", map[string]any{"request_id": reqID})
		if err != nil {
			return "", err
		}
		res, _ := raw.(map[string]any)
		status, _ := res["status"].(string)
		if status == "pending" {
			time.Sleep(100 * time.Millisecond)
			continue
		}
		if status == "cleanup_pending" {
			return "", fmt.Errorf("OS file picker cleanup is unconfirmed; do not replay")
		}
		if status == "selected" {
			uri, _ := res["uri"].(string)
			if strings.HasPrefix(uri, "file://") {
				rawPath := strings.TrimPrefix(uri, "file://")
				if decoded, err := url.PathUnescape(rawPath); err == nil {
					return decoded, nil
				}
				return rawPath, nil
			}
			return uri, nil
		}
		if status == "cancelled" {
			return "", nil
		}
		errMsg, _ := res["error"].(string)
		if errMsg == "" {
			errMsg = "file picker failed"
		}
		return "", fmt.Errorf("%s", errMsg)
	}
}

// OpenFile opens the system file picker and returns the selected file path, or "" if cancelled.
func OpenFile(title string) (string, error) {
	if title == "" {
		title = "Open file"
	}
	return runPicker("file", title, "YUOS_DEV_OPEN_FILE", "")
}

// SaveFile opens the system Save dialog and returns the chosen path, or "" if cancelled.
func SaveFile(defaultName, title string) (string, error) {
	if strings.TrimSpace(defaultName) == "" {
		return "", fmt.Errorf("SaveFile: defaultName must be non-empty")
	}
	if title == "" {
		title = "Save file"
	}
	return runPicker("save", title, "YUOS_DEV_SAVE_FILE", defaultName)
}

// SelectFolder opens the system folder picker and returns the selected directory path, or "" if cancelled.
func SelectFolder(title string) (string, error) {
	if title == "" {
		title = "Select folder"
	}
	return runPicker("folder", title, "YUOS_DEV_SELECT_FOLDER", "")
}

// ConfirmOwner asks whoever is at the computer to confirm that they are its
// owner, before showing or doing something that only the owner should.
//
// Yu OS shows its own prompt with the App's name and reason, one short sentence
// in the App's language of at most 256 bytes. It takes the sign-in password
// itself, so the App never sees it. False when they cancel or don't answer. Yu OS
// asks every time; the App decides how long an answer counts. Needs no permission.
func ConfirmOwner(reason string) (bool, error) {
	input, err := json.Marshal(map[string]any{"reason": reason})
	if err != nil {
		return false, err
	}
	answer, err := yuCallJSONTimeout(context.Background(), 0, "ConfirmOwner",
		[]string{"__gui-confirm-owner", "--request-stdin"}, input)
	if err != nil {
		return false, err
	}
	return asBool(asMap(answer.Data)["confirmed"]), nil
}

func Context(files []string) (*GuiContext, error) {
	appID := os.Getenv("YUOS_APP_ID")
	if appID == "" {
		return nil, fmt.Errorf("YUOS_APP_ID is required for a GUI launch")
	}
	if files == nil {
		var err error
		files, err = filesFromEnv()
		if err != nil {
			return nil, err
		}
	}
	return &GuiContext{AppID: appID, Files: files}, nil
}

// OpenAgentOverlay summons the system "Ask Yu OS" agent overlay through the
// fixed packaged launcher's authenticated Unix-socket protocol. Pass a
// non-empty hint to ground the agent's first response in the app's
// current state without polluting the visible chat transcript.
//
// The overlay is detached: it outlives this call and is not tied to the
// app's stdio or event loop. Returns an error if the overlay binary is
// missing (e.g. a headless box with no desktop shell).
func (c *GuiContext) OpenAgentOverlay(hint string) error {
	return sendAskYuRequest(map[string]any{"protocol": askYuProtocol, "app": c.AppID, "hint": hint})
}

func sendAskYuRequest(request map[string]any) error {
	if err := validateAskYuLauncher(); err != nil {
		return err
	}
	payload, err := json.Marshal(request)
	if err != nil {
		return err
	}
	if len(payload) > askYuRequestLimit {
		return fmt.Errorf("Ask Yu OS request exceeds the protocol limit")
	}
	cmd := exec.Command(askYuLauncher, "--protocol", fmt.Sprint(askYuProtocol))
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		return err
	}
	cmd.Stderr = nil
	if err := cmd.Start(); err != nil {
		return err
	}
	type announcementResult struct {
		endpoint string
		err      error
	}
	announced := make(chan announcementResult, 1)
	go func() {
		line, err := bufio.NewReader(io.LimitReader(stdout, 257)).ReadString('\n')
		if err != nil {
			announced <- announcementResult{err: err}
			return
		}
		if len(line) > 256 {
			announced <- announcementResult{err: fmt.Errorf("Ask Yu OS socket announcement is too long")}
			return
		}
		prefix := fmt.Sprintf("SOCKET %d @", askYuProtocol)
		if !strings.HasPrefix(line, prefix) || !strings.HasSuffix(line, "\n") {
			announced <- announcementResult{err: fmt.Errorf("invalid Ask Yu OS socket announcement")}
			return
		}
		announced <- announcementResult{
			endpoint: "@" + strings.TrimSuffix(strings.TrimPrefix(line, prefix), "\n"),
		}
	}()
	var endpoint string
	select {
	case result := <-announced:
		if result.err != nil {
			_ = cmd.Process.Kill()
			_ = cmd.Wait()
			return result.err
		}
		endpoint = result.endpoint
	case <-time.After(5 * time.Second):
		_ = cmd.Process.Kill()
		_ = cmd.Wait()
		return fmt.Errorf("Ask Yu OS launcher readiness timed out")
	}
	if endpoint == "@" {
		_ = cmd.Process.Kill()
		_ = cmd.Wait()
		return fmt.Errorf("empty Ask Yu OS socket endpoint")
	}
	connection, err := net.DialTimeout("unix", endpoint, 5*time.Second)
	if err != nil {
		_ = cmd.Process.Kill()
		_ = cmd.Wait()
		return err
	}
	defer connection.Close()
	if err := connection.SetDeadline(time.Now().Add(5 * time.Second)); err != nil {
		_ = cmd.Process.Kill()
		_ = cmd.Wait()
		return err
	}
	readyMessage := make([]byte, len("READY 1\n"))
	if _, err := io.ReadFull(connection, readyMessage); err != nil || string(readyMessage) != "READY 1\n" {
		_ = cmd.Process.Kill()
		_ = cmd.Wait()
		if err != nil {
			return err
		}
		return fmt.Errorf("unexpected Ask Yu OS launcher handshake")
	}
	frame := make([]byte, 4+len(payload))
	binary.BigEndian.PutUint32(frame, uint32(len(payload)))
	copy(frame[4:], payload)
	if _, err := io.Copy(connection, bytes.NewReader(frame)); err != nil {
		_ = cmd.Process.Kill()
		_ = cmd.Wait()
		return err
	}
	unixConnection, ok := connection.(*net.UnixConn)
	if !ok {
		_ = cmd.Process.Kill()
		_ = cmd.Wait()
		return fmt.Errorf("Ask Yu OS launcher did not provide a Unix socket")
	}
	if err := unixConnection.CloseWrite(); err != nil {
		_ = cmd.Process.Kill()
		_ = cmd.Wait()
		return err
	}
	accepted := make([]byte, len("ACCEPTED 1\n"))
	if _, err := io.ReadFull(connection, accepted); err != nil || string(accepted) != "ACCEPTED 1\n" {
		_ = cmd.Process.Kill()
		_ = cmd.Wait()
		if err != nil {
			return err
		}
		return fmt.Errorf("unexpected Ask Yu OS acceptance response")
	}
	go func() { _ = cmd.Wait() }()
	return nil
}

func validateAskYuLauncher() error {
	for _, path := range []string{"/usr", "/usr/local", "/usr/local/bin"} {
		info, err := os.Lstat(path)
		if err != nil {
			return err
		}
		statInfo, ok := info.Sys().(*syscall.Stat_t)
		if !ok || info.Mode()&os.ModeSymlink != 0 || !info.IsDir() ||
			statInfo.Uid != 0 || info.Mode().Perm()&0o022 != 0 {
			return fmt.Errorf("untrusted Ask Yu OS launcher parent: %s", path)
		}
	}
	info, err := os.Lstat(askYuLauncher)
	if err != nil {
		return err
	}
	statInfo, ok := info.Sys().(*syscall.Stat_t)
	if !ok || info.Mode()&os.ModeSymlink != 0 || !info.Mode().IsRegular() ||
		statInfo.Uid != 0 || info.Mode().Perm()&0o111 == 0 ||
		info.Mode().Perm()&0o022 != 0 {
		return fmt.Errorf("untrusted Ask Yu OS launcher")
	}
	return nil
}

func filesFromEnv() ([]string, error) {
	raw := os.Getenv("YUOS_ARGS_JSON")
	if raw == "" {
		return nil, nil
	}
	var parsed []string
	if err := json.Unmarshal([]byte(raw), &parsed); err != nil {
		return nil, fmt.Errorf("YUOS_ARGS_JSON must be an array of strings: %w", err)
	}
	return parsed, nil
}
