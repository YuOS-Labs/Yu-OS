package yuossdk

import (
	"encoding/json"
	"fmt"
	"os"
	"strings"
	"unicode"
)

// MaxWorkspaceOfferItems bounds a single unprivileged Workspace share hand-off.
const MaxWorkspaceOfferItems = 16

// Workspace describes one OS-owned Workspace domain.
type Workspace struct {
	ID             string `json:"id"`
	Name           string `json:"name"`
	Description    string `json:"description"`
	Context        string `json:"context"`
	State          string `json:"state"`
	Revision       uint64 `json:"revision"`
	AccessRevision uint64 `json:"access_revision,omitempty"`
	CleanupPending bool   `json:"cleanup_pending,omitempty"`
	CreatedAt      string `json:"created_at"`
	UpdatedAt      string `json:"updated_at"`
}

// WorkspaceResourceTag is a read-only file or directory shared with a Workspace.
type WorkspaceResourceTag struct {
	ID          string `json:"id"`
	WorkspaceID string `json:"workspace_id"`
	Path        string `json:"path"`
	Kind        string `json:"kind"`
	CreatedAt   string `json:"created_at"`
}

// Covers reports whether a shared path covers candidate (exact file or directory descendant).
func (t WorkspaceResourceTag) Covers(candidate string) bool {
	if t.Kind == "directory" {
		prefix := strings.TrimRight(t.Path, "/") + "/"
		return candidate == t.Path || strings.HasPrefix(candidate, prefix)
	}
	return candidate == t.Path
}

// WorkspaceObjectMember is a canonical App ObjectRef shared with a Workspace.
type WorkspaceObjectMember struct {
	ID          string    `json:"id"`
	WorkspaceID string    `json:"workspace_id"`
	Object      ObjectRef `json:"object"`
	CreatedAt   string    `json:"created_at"`
}

// WorkspaceNote is a shared owner note or Agent report inside a Workspace.
type WorkspaceNote struct {
	ID          string  `json:"id"`
	WorkspaceID string  `json:"workspace_id"`
	Title       string  `json:"title"`
	Content     string  `json:"content"`
	Source      string  `json:"source"`
	SourceJobID *string `json:"source_job_id"`
	Revision    uint64  `json:"revision"`
	CreatedAt   string  `json:"created_at"`
	UpdatedAt   string  `json:"updated_at"`
}

// WorkspaceView is the full state of one Workspace returned by GetWorkspace and mutations.
type WorkspaceView struct {
	Schema      uint32                  `json:"schema"`
	Workspace   Workspace               `json:"workspace"`
	Notes       []WorkspaceNote         `json:"notes"`
	Tags        []WorkspaceResourceTag  `json:"tags"`
	Objects     []WorkspaceObjectMember `json:"objects"`
	ActivityIDs []string                `json:"activity_ids"`
}

// WorkspacePatch selects fields to update on a Workspace definition.
type WorkspacePatch struct {
	Name        *string
	Description *string
	Context     *string
}

func validateWorkspacePath(path string) error {
	if path == "" || len(path) > 4096 || !strings.HasPrefix(path, "/") || path == "/" {
		return fmt.Errorf("Workspace path must be a normalized absolute Linux path")
	}
	for _, r := range path {
		if unicode.IsControl(r) {
			return fmt.Errorf("Workspace path must not contain control characters")
		}
	}
	for _, part := range strings.Split(path, "/") {
		if part == "." || part == ".." {
			return fmt.Errorf("Workspace path must be normalized")
		}
	}
	return nil
}

// EncodeWorkspaceOffer validates and builds the Ask Yu OS workspace_share payload.
func EncodeWorkspaceOffer(appID string, paths []string, objects []ObjectRef) (map[string]any, error) {
	resolvedApp := strings.TrimSpace(appID)
	if resolvedApp == "" {
		resolvedApp = strings.TrimSpace(os.Getenv("YUOS_APP_ID"))
	}
	if resolvedApp == "" {
		return nil, fmt.Errorf("offer requires YUOS_APP_ID or an explicit appID")
	}
	total := len(paths) + len(objects)
	if total == 0 || total > MaxWorkspaceOfferItems {
		return nil, fmt.Errorf("Workspace offer requires 1..=%d items (got %d)", MaxWorkspaceOfferItems, total)
	}
	var checkedPaths []string
	seenPaths := map[string]bool{}
	for _, p := range paths {
		if err := validateWorkspacePath(p); err != nil {
			return nil, err
		}
		if !seenPaths[p] {
			seenPaths[p] = true
			checkedPaths = append(checkedPaths, p)
		}
	}
	var checkedObjects []string
	seenObjects := map[string]bool{}
	for _, obj := range objects {
		uri, err := FormatReference(obj)
		if err != nil {
			return nil, err
		}
		if !seenObjects[uri] {
			seenObjects[uri] = true
			checkedObjects = append(checkedObjects, uri)
		}
	}
	req := map[string]any{
		"protocol": askYuProtocol,
		"app":      resolvedApp,
		"intent":   "workspace_share",
	}
	if len(checkedPaths) > 0 {
		req["paths"] = checkedPaths
	}
	if len(checkedObjects) > 0 {
		req["objects"] = checkedObjects
	}
	return req, nil
}

// OfferToWorkspace asks the OS Agent UI to open the Workspace sharing sheet with pre-filled items.
func OfferToWorkspace(appID string, paths []string, objects []ObjectRef) error {
	req, err := EncodeWorkspaceOffer(appID, paths, objects)
	if err != nil {
		return err
	}
	return sendAskYuRequest(req)
}

func callWorkspace(request map[string]any, out any) error {
	input, err := json.Marshal(request)
	if err != nil {
		return err
	}
	if len(input) > 256*1024 {
		return &UnavailableError{Msg: "Workspace request exceeds 256 KiB"}
	}
	outcome, err := yuCallJSON("workspace", []string{"__workspace", "--request-stdin"}, input)
	if err != nil {
		return err
	}
	raw, err := json.Marshal(outcome.Data)
	if err != nil {
		return err
	}
	return json.Unmarshal(raw, out)
}

func changeWorkspace(action map[string]any) (WorkspaceView, error) {
	var view WorkspaceView
	err := callWorkspace(map[string]any{"operation": "change", "change": action}, &view)
	return view, err
}

// ListWorkspaces lists every non-deleted Workspace owned by the current user (workspace.observe).
func ListWorkspaces() ([]Workspace, error) {
	var reply struct {
		Workspaces []Workspace `json:"workspaces"`
	}
	if err := callWorkspace(map[string]any{"operation": "list"}, &reply); err != nil {
		return nil, err
	}
	return reply.Workspaces, nil
}

// GetWorkspace reads one Workspace with its shared paths, object members, and notes (workspace.observe).
func GetWorkspace(id string) (WorkspaceView, error) {
	var view WorkspaceView
	err := callWorkspace(map[string]any{"operation": "get", "id": id}, &view)
	return view, err
}

// WorkspacesForPath returns all active Workspaces whose shared paths cover path.
func WorkspacesForPath(path string) ([]Workspace, error) {
	if err := validateWorkspacePath(path); err != nil {
		return nil, err
	}
	all, err := ListWorkspaces()
	if err != nil {
		return nil, err
	}
	var matched []Workspace
	for _, ws := range all {
		if ws.State != "active" {
			continue
		}
		view, err := GetWorkspace(ws.ID)
		if err != nil {
			return nil, err
		}
		for _, tag := range view.Tags {
			if tag.Covers(path) {
				matched = append(matched, view.Workspace)
				break
			}
		}
	}
	return matched, nil
}

// WorkspacesForObject returns all active Workspaces containing the canonical ObjectRef.
func WorkspacesForObject(obj ObjectRef) ([]Workspace, error) {
	targetURI, err := FormatReference(obj)
	if err != nil {
		return nil, err
	}
	all, err := ListWorkspaces()
	if err != nil {
		return nil, err
	}
	var matched []Workspace
	for _, ws := range all {
		if ws.State != "active" {
			continue
		}
		view, err := GetWorkspace(ws.ID)
		if err != nil {
			return nil, err
		}
		for _, m := range view.Objects {
			if u, err := FormatReference(m.Object); err == nil && u == targetURI {
				matched = append(matched, view.Workspace)
				break
			}
		}
	}
	return matched, nil
}

// CreateWorkspace creates a new Workspace (workspace.observe + workspace.manage).
func CreateWorkspace(name, description, context string) (WorkspaceView, error) {
	return changeWorkspace(map[string]any{
		"action": "create",
		"draft":  map[string]any{"name": name, "description": description, "context": context},
	})
}

// UpdateWorkspace updates selected fields of a Workspace against its current revision.
func UpdateWorkspace(id string, patch WorkspacePatch) (WorkspaceView, error) {
	current, err := GetWorkspace(id)
	if err != nil {
		return WorkspaceView{}, err
	}
	name := current.Workspace.Name
	if patch.Name != nil {
		name = *patch.Name
	}
	desc := current.Workspace.Description
	if patch.Description != nil {
		desc = *patch.Description
	}
	ctx := current.Workspace.Context
	if patch.Context != nil {
		ctx = *patch.Context
	}
	return changeWorkspace(map[string]any{
		"action":            "update",
		"id":                id,
		"expected_revision": current.Workspace.Revision,
		"draft":             map[string]any{"name": name, "description": desc, "context": ctx},
	})
}

// ArchiveWorkspace archives or restores a Workspace.
func ArchiveWorkspace(id string, archived bool) (WorkspaceView, error) {
	current, err := GetWorkspace(id)
	if err != nil {
		return WorkspaceView{}, err
	}
	return changeWorkspace(map[string]any{
		"action":            "archive",
		"id":                id,
		"expected_revision": current.Workspace.Revision,
		"archived":          archived,
	})
}

// ShareWorkspacePath shares an absolute file or folder path read-only with a Workspace.
func ShareWorkspacePath(id, path string) (WorkspaceView, error) {
	if err := validateWorkspacePath(path); err != nil {
		return WorkspaceView{}, err
	}
	current, err := GetWorkspace(id)
	if err != nil {
		return WorkspaceView{}, err
	}
	return changeWorkspace(map[string]any{
		"action":            "tag",
		"id":                id,
		"expected_revision": current.Workspace.Revision,
		"path":              path,
	})
}

// UnshareWorkspacePath removes a shared path from a Workspace by its shareID.
func UnshareWorkspacePath(id, shareID string) (WorkspaceView, error) {
	current, err := GetWorkspace(id)
	if err != nil {
		return WorkspaceView{}, err
	}
	return changeWorkspace(map[string]any{
		"action":            "untag",
		"id":                id,
		"expected_revision": current.Workspace.Revision,
		"tag_id":            shareID,
	})
}

// ShareWorkspaceObject shares a canonical App ObjectRef with a Workspace.
func ShareWorkspaceObject(id string, obj ObjectRef) (WorkspaceView, error) {
	if _, err := FormatReference(obj); err != nil {
		return WorkspaceView{}, err
	}
	current, err := GetWorkspace(id)
	if err != nil {
		return WorkspaceView{}, err
	}
	clean := map[string]any{
		"app_id":      obj.AppId,
		"object_type": obj.ObjectType,
		"object_id":   obj.ObjectId,
	}
	if obj.Revision != nil {
		clean["revision"] = *obj.Revision
	}
	return changeWorkspace(map[string]any{
		"action":            "attach_object",
		"id":                id,
		"expected_revision": current.Workspace.Revision,
		"object":            clean,
	})
}

// UnshareWorkspaceObject removes an App object member from a Workspace by its memberID.
func UnshareWorkspaceObject(id, memberID string) (WorkspaceView, error) {
	current, err := GetWorkspace(id)
	if err != nil {
		return WorkspaceView{}, err
	}
	return changeWorkspace(map[string]any{
		"action":            "detach_object",
		"id":                id,
		"expected_revision": current.Workspace.Revision,
		"member_id":         memberID,
	})
}
