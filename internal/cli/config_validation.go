// Package cli wires CLI commands to application services.
package cli

import (
	"fmt"
	"strings"

	"github.com/BurntSushi/toml"
	"github.com/evanmschultz/hylla/internal/core"
)

// validateConfigForAPIKeys blocks API keys from being stored in TOML.
func validateConfigForAPIKeys(meta toml.MetaData, config core.Config) error {
	if err := validateProviderEnvNames(config); err != nil {
		return err
	}
	for _, key := range meta.Undecoded() {
		keyText := strings.ToLower(key.String())
		if strings.Contains(keyText, "api_key") && !strings.Contains(keyText, "api_key_env") {
			return fmt.Errorf("config field %q looks like an API key; store secrets in .hylla/.env or environment variables instead", key.String())
		}
	}
	return nil
}

// validateProviderEnvNames ensures provider api_key_env values look like env var names.
func validateProviderEnvNames(config core.Config) error {
	for name, provider := range config.Providers {
		value := strings.TrimSpace(provider.APIKeyEnv)
		if value == "" {
			continue
		}
		if !isEnvVarName(value) {
			return fmt.Errorf("providers.%s.api_key_env must be an environment variable name; do not place API keys in config.toml", name)
		}
	}
	return nil
}
