package httpapi

import (
	"encoding/json/v2"
	"maps"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"testing"
)

func TestHealthAndIdentityBoundary(t *testing.T) {
	handler := New(nil)
	for _, tc := range []struct {
		path   string
		status int
	}{{"/api/v1/health", http.StatusOK}, {"/api/v1/identity", http.StatusUnauthorized}} {
		response := httptest.NewRecorder()
		handler.ServeHTTP(response, httptest.NewRequest(http.MethodGet, tc.path, nil))
		if response.Code != tc.status {
			t.Fatalf("%s: got %d", tc.path, response.Code)
		}
		if response.Header().Get("Cache-Control") != "no-store" {
			t.Fatal("identity responses must not be cached")
		}
	}
}

func TestErrorCodesMatchTheContract(t *testing.T) {
	data, err := os.ReadFile("../../../packages/api/openapi.json")
	if err != nil {
		t.Fatal(err)
	}
	var contract struct {
		Components struct {
			Schemas struct {
				Error struct {
					Properties struct {
						Code struct {
							Enum []string `json:"enum"`
						} `json:"code"`
					} `json:"properties"`
				} `json:"Error"`
			} `json:"schemas"`
		} `json:"components"`
	}
	if err := json.Unmarshal(data, &contract); err != nil {
		t.Fatal(err)
	}
	files, err := filepath.Glob("*.go")
	if err != nil {
		t.Fatal(err)
	}
	used := map[string]bool{}
	code := regexp.MustCompile(`(?:fail\(w, [^,]+, |"code": )"([a-z_]+)"`)
	for _, file := range files {
		if strings.HasSuffix(file, "_test.go") {
			continue
		}
		source, err := os.ReadFile(file)
		if err != nil {
			t.Fatal(err)
		}
		for _, match := range code.FindAllSubmatch(source, -1) {
			used[string(match[1])] = true
		}
	}
	if got := slices.Sorted(maps.Keys(used)); !slices.Equal(got, contract.Components.Schemas.Error.Properties.Code.Enum) {
		t.Fatalf("the server returns %v, the contract lists %v", got, contract.Components.Schemas.Error.Properties.Code.Enum)
	}
}
