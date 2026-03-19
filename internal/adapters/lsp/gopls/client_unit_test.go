package gopls

import (
	"errors"
	"testing"
)

// recordingLogger captures debug messages for unit assertions.
type recordingLogger struct {
	messages []string
	keyvals  [][]any
}

// Debug records one debug log message.
func (l *recordingLogger) Debug(msg string, keyvals ...any) {
	if l == nil {
		return
	}
	l.messages = append(l.messages, msg)
	l.keyvals = append(l.keyvals, append([]any(nil), keyvals...))
}

// TestClient_RequestDebug_SuccessSuppressed verifies successful request traces stay out of the debug stream.
func TestClient_RequestDebug_SuccessSuppressed(t *testing.T) {
	t.Parallel()

	logger := &recordingLogger{}
	client := &Client{
		logger:       logger,
		debugLogging: true,
	}

	client.requestDebug("gopls definition failed", nil, "uri", "file:///tmp/main.go")

	if len(logger.messages) != 0 {
		t.Fatalf("expected no request debug logs for successful requests, got %#v", logger.messages)
	}
}

// TestClient_RequestDebug_DisabledSuppressed verifies request traces stay quiet when deep gopls logging is disabled.
func TestClient_RequestDebug_DisabledSuppressed(t *testing.T) {
	t.Parallel()

	logger := &recordingLogger{}
	client := &Client{
		logger:       logger,
		debugLogging: false,
	}

	client.requestDebug("gopls definition failed", errors.New("boom"), "uri", "file:///tmp/main.go", "duration", "12ms")

	if len(logger.messages) != 0 {
		t.Fatalf("expected no request debug logs when deep logging is disabled, got %#v", logger.messages)
	}
}

// TestClient_RequestDebug_FailureLogged verifies failed requests still surface a concise debug diagnostic when deep logging is enabled.
func TestClient_RequestDebug_FailureLogged(t *testing.T) {
	t.Parallel()

	logger := &recordingLogger{}
	client := &Client{
		logger:       logger,
		debugLogging: true,
	}

	client.requestDebug("gopls definition failed", errors.New("boom"), "uri", "file:///tmp/main.go", "duration", "12ms")

	if len(logger.messages) != 1 {
		t.Fatalf("expected one request debug log, got %d", len(logger.messages))
	}
	if logger.messages[0] != "gopls definition failed" {
		t.Fatalf("request debug message = %q, want %q", logger.messages[0], "gopls definition failed")
	}
	if len(logger.keyvals[0]) != 6 {
		t.Fatalf("request debug keyvals length = %d, want 6", len(logger.keyvals[0]))
	}
	if key, ok := logger.keyvals[0][4].(string); !ok || key != "err" {
		t.Fatalf("expected final key to be err, got %#v", logger.keyvals[0])
	}
}
