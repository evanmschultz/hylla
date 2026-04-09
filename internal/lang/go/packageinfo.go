// Package golang provides Go-specific DTOs for language adapters.
package golang

import (
	"bufio"
	"fmt"
	"os"
	"path/filepath"
	"strings"
)

// CanonicalizeLoadedPackageInfo normalizes one loaded package to a stable in-repo import path when possible.
func CanonicalizeLoadedPackageInfo(info PackageInfo, filePaths []string) PackageInfo {
	for _, path := range filePaths {
		path = strings.TrimSpace(path)
		if path == "" {
			continue
		}
		canonical, err := CanonicalPackageInfoForFile(path)
		if err != nil {
			continue
		}
		if info.Name != "" {
			canonical.Name = info.Name
		}
		if info.ModuleVersion != "" {
			canonical.ModuleVersion = info.ModuleVersion
		}
		if info.GoVersion != "" {
			canonical.GoVersion = info.GoVersion
		}
		info.ImportPath = canonical.ImportPath
		info.ModulePath = canonical.ModulePath
		info.GoVersion = canonical.GoVersion
		if info.Name == "" {
			info.Name = canonical.Name
		}
		return info
	}
	return info
}

// CanonicalPackageInfoForFile derives stable package metadata for one file from the nearest module root.
func CanonicalPackageInfoForFile(filePath string) (PackageInfo, error) {
	root, err := ModuleRootFromPath(filePath)
	if err != nil {
		return PackageInfo{}, err
	}
	modulePath, goVersion, err := ModuleInfoFromGoMod(filepath.Join(root, "go.mod"))
	if err != nil {
		return PackageInfo{}, err
	}
	importPath, err := CanonicalPackageImportPath(filePath, modulePath)
	if err != nil {
		return PackageInfo{}, err
	}
	name, _ := PackageNameFromFile(filePath)
	return PackageInfo{
		ImportPath: importPath,
		Name:       name,
		ModulePath: modulePath,
		GoVersion:  goVersion,
	}, nil
}

// CanonicalPackageImportPath derives the stable module-relative import path for one file.
func CanonicalPackageImportPath(filePath string, modulePath string) (string, error) {
	if strings.TrimSpace(filePath) == "" {
		return "", fmt.Errorf("file path is empty")
	}
	modulePath = strings.TrimSpace(modulePath)
	if modulePath == "" {
		return "", fmt.Errorf("module path is empty")
	}
	root, err := ModuleRootFromPath(filePath)
	if err != nil {
		return "", err
	}
	rel, err := filepath.Rel(root, filepath.Dir(filePath))
	if err != nil {
		return "", fmt.Errorf("relative import path: %w", err)
	}
	importPath := modulePath
	if rel != "." {
		importPath = modulePath + "/" + filepath.ToSlash(rel)
	}
	return importPath, nil
}

// ModuleRootFromPath walks upward to find the nearest go.mod file for one path.
func ModuleRootFromPath(filePath string) (string, error) {
	if strings.TrimSpace(filePath) == "" {
		return "", fmt.Errorf("file path is empty")
	}
	dir := filepath.Dir(filePath)
	for {
		if _, err := os.Stat(filepath.Join(dir, "go.mod")); err == nil {
			return dir, nil
		}
		parent := filepath.Dir(dir)
		if parent == dir {
			return "", fmt.Errorf("go.mod not found for %s", filePath)
		}
		dir = parent
	}
}

// ModuleInfoFromGoMod extracts the module path and Go version from one go.mod file.
func ModuleInfoFromGoMod(path string) (string, string, error) {
	file, err := os.Open(path)
	if err != nil {
		return "", "", fmt.Errorf("open go.mod: %w", err)
	}
	defer func() {
		_ = file.Close()
	}()

	var modulePath string
	var goVersion string
	scanner := bufio.NewScanner(file)
	for scanner.Scan() {
		line := strings.TrimSpace(scanner.Text())
		if line == "" || strings.HasPrefix(line, "//") {
			continue
		}
		fields := strings.Fields(line)
		if len(fields) < 2 {
			continue
		}
		switch fields[0] {
		case "module":
			modulePath = fields[1]
		case "go":
			goVersion = fields[1]
		}
		if modulePath != "" && goVersion != "" {
			break
		}
	}
	if err := scanner.Err(); err != nil {
		return "", "", fmt.Errorf("scan go.mod: %w", err)
	}
	if modulePath == "" {
		return "", "", fmt.Errorf("module path missing in go.mod")
	}
	return modulePath, goVersion, nil
}

// PackageNameFromFile extracts the declared package name from one Go source file.
func PackageNameFromFile(path string) (string, error) {
	content, err := os.ReadFile(path)
	if err != nil {
		return "", fmt.Errorf("read source: %w", err)
	}
	scanner := bufio.NewScanner(strings.NewReader(string(content)))
	for scanner.Scan() {
		line := strings.TrimSpace(scanner.Text())
		if strings.HasPrefix(line, "package ") {
			fields := strings.Fields(line)
			if len(fields) >= 2 {
				return fields[1], nil
			}
			break
		}
	}
	if err := scanner.Err(); err != nil {
		return "", fmt.Errorf("scan package name: %w", err)
	}
	return "", fmt.Errorf("package name not found in %s", path)
}
