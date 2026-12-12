package yuossdk

import "fmt"

// ValidPermissions lists the coarse-grained App permissions a manifest may declare.
var ValidPermissions = []string{
	"network",
	"background",
	"usb",
	"printing",
	"files",
	"camera",
	"microphone",
	"location",
	"bluetooth",
	"contacts",
	"calendar",
	"calendar-invitations",
	"calendar-write",
	"screen",
	"notifications",
	"apps",
	"clipboard",
	"ai",
	"browser",
	"full-disk",
	"accessibility",
	"input-monitoring",
}

func validatePermissions(manifest map[string]any) error {
	raw, present := manifest["permissions"]
	if !present {
		return nil
	}
	perms, ok := raw.([]any)
	if !ok {
		return fmt.Errorf("App manifest `permissions` must be an array")
	}
	seen := make(map[string]bool, len(perms))
	for _, entry := range perms {
		name, ok := entry.(string)
		valid := false
		for _, permission := range ValidPermissions {
			valid = valid || (ok && name == permission)
		}
		if !valid {
			return fmt.Errorf("unknown or invalid permission `%v`", entry)
		}
		if seen[name] {
			return fmt.Errorf("permission `%s` is declared twice", name)
		}
		seen[name] = true
	}
	return nil
}
