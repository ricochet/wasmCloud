package v1alpha1

import (
	"os"
	"path/filepath"
	"testing"

	"gopkg.in/yaml.v3"
)

// TestComponentsAreKeyedForServerSideApply checks the generated CRDs key
// every components list by name, and keep the maps a field manager writes
// one key of granular, so server-side apply can own a single component's
// config and environment entries.
func TestComponentsAreKeyedForServerSideApply(t *testing.T) {
	for _, file := range []string{
		"runtime.wasmcloud.dev_workloads.yaml",
		"runtime.wasmcloud.dev_workloadreplicasets.yaml",
		"runtime.wasmcloud.dev_workloaddeployments.yaml",
		"runtime.wasmcloud.dev_workloaddaemonsets.yaml",
	} {
		t.Run(file, func(t *testing.T) {
			lists := findProperties(loadCRD(t, file), "components")
			if len(lists) == 0 {
				t.Fatalf("no components list in %s", file)
			}
			for _, list := range lists {
				if list["x-kubernetes-list-type"] != "map" {
					t.Errorf("components list type = %v, want map", list["x-kubernetes-list-type"])
				}
				keys, _ := asSlice(list["x-kubernetes-list-map-keys"])
				if len(keys) != 1 || keys[0] != "name" {
					t.Errorf("components list map keys = %v, want [name]", keys)
				}
				items, _ := asMap(list["items"])
				required, _ := asSlice(items["required"])
				if !contains(required, "name") {
					t.Errorf("component name is not required: %v", required)
				}
				for _, config := range findProperties(items, "config") {
					if mapType, ok := config["x-kubernetes-map-type"]; ok && mapType != "granular" {
						t.Errorf("a component config map is %v, want granular", mapType)
					}
				}
			}
		})
	}
}

func loadCRD(t *testing.T, file string) map[string]any {
	t.Helper()
	data, err := os.ReadFile(filepath.Join("..", "..", "..", "config", "crd", "bases", file))
	if err != nil {
		t.Fatalf("read CRD: %v", err)
	}
	var crd map[string]any
	if err := yaml.Unmarshal(data, &crd); err != nil {
		t.Fatalf("parse CRD: %v", err)
	}
	return crd
}

// findProperties returns every schema reached through a `properties` entry
// named name, anywhere under node.
func findProperties(node any, name string) []map[string]any {
	var found []map[string]any
	switch value := node.(type) {
	case map[string]any:
		if properties, ok := asMap(value["properties"]); ok {
			if schema, ok := asMap(properties[name]); ok {
				found = append(found, schema)
			}
		}
		for _, child := range value {
			found = append(found, findProperties(child, name)...)
		}
	case []any:
		for _, child := range value {
			found = append(found, findProperties(child, name)...)
		}
	}
	return found
}

func contains(values []any, want string) bool {
	for _, value := range values {
		if value == want {
			return true
		}
	}
	return false
}
