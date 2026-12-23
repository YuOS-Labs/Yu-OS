package yuossdk

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strings"
	"sync"
)

type localeCatalog struct {
	language string
	messages map[string]string
}

var localePlaceholder = regexp.MustCompile(`\{\w+\}`)

var appCatalog = sync.OnceValue(func() localeCatalog {
	manifest := os.Getenv("YUOS_APP_MANIFEST")
	directory := filepath.Join(filepath.Dir(manifest), "locales")
	available := []string{"en"}
	files, _ := filepath.Glob(filepath.Join(directory, "*.json"))
	for _, file := range files {
		available = append(available, strings.TrimSuffix(filepath.Base(file), ".json"))
	}
	sort.Strings(available)
	catalog := localeCatalog{language: chooseLanguage(available, PreferredLanguages())}
	file := filepath.Join(directory, catalog.language+".json")
	content, err := os.ReadFile(file)
	if os.IsNotExist(err) {
		return catalog
	}
	if err == nil {
		err = json.Unmarshal(content, &catalog.messages)
	}
	if err != nil {
		panic(fmt.Sprintf("%s: %v", file, err))
	}
	return catalog
})

func chooseLanguage(available, preferred []string) string {
	base := func(tag string) string { return strings.ToLower(strings.Split(tag, "-")[0]) }
	for _, wanted := range preferred {
		for _, tag := range available {
			if strings.EqualFold(tag, wanted) {
				return tag
			}
		}
		for _, tag := range available {
			if base(tag) == base(wanted) {
				return tag
			}
		}
	}
	return "en"
}

// PreferredLanguages returns the user's languages as BCP 47 tags such as
// zh-CN, most wanted first.
func PreferredLanguages() []string {
	value := ""
	for _, name := range []string{"LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"} {
		if value = os.Getenv(name); value != "" {
			break
		}
	}
	var tags []string
	for _, tag := range strings.Split(value, ":") {
		tag, _, _ = strings.Cut(tag, ".")
		tag, _, _ = strings.Cut(tag, "@")
		if tag != "" && tag != "C" && tag != "POSIX" {
			tags = append(tags, strings.ReplaceAll(tag, "_", "-"))
		}
	}
	return tags
}

// Language returns the language the App is shown in: the first of the user's
// languages the App has a translation for, otherwise en.
func Language() string { return appCatalog().language }

// Localized returns text in the App's language, with its {name} placeholders
// filled in from pairs of names and values.
//
// As on macOS, the system decides the language and the App ships its
// translations. Put them in locales/<language>.json beside app.json; each file
// maps the English text written in the code to that language:
//
//	{"Save": "保存", "{count} files selected": "已选择 {count} 个文件"}
//
//	yuossdk.Localized("Save")
//	yuossdk.Localized("{count} files selected", "count", 3)
//
// Text without a translation stays in English. A change of the system language
// applies the next time the App starts.
func Localized(text string, values ...any) string {
	if message, ok := appCatalog().messages[text]; ok {
		text = message
	}
	return localePlaceholder.ReplaceAllStringFunc(text, func(placeholder string) string {
		for i := 0; i+1 < len(values); i += 2 {
			if placeholder == fmt.Sprintf("{%v}", values[i]) {
				return fmt.Sprint(values[i+1])
			}
		}
		return placeholder
	})
}
