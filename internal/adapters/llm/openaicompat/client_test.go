package openaicompat_test

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"testing"

	"github.com/evanmschultz/hylla/internal/adapters/llm/openaicompat"
)

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

// chatResponse builds a minimal OpenAI-shaped chat completion response body.
func chatResponse(content string) []byte {
	body, _ := json.Marshal(map[string]any{
		"choices": []map[string]any{
			{"message": map[string]string{"content": content}},
		},
	})
	return body
}

// embedResponse builds a minimal OpenAI-shaped embeddings response body.
func embedResponse(vecs [][]float64) []byte {
	data := make([]map[string]any, len(vecs))
	for i, v := range vecs {
		data[i] = map[string]any{"embedding": v}
	}
	body, _ := json.Marshal(map[string]any{"data": data})
	return body
}

// ---------------------------------------------------------------------------
// NewClient validation
// ---------------------------------------------------------------------------

func TestNewClient_EmptyBaseURL(t *testing.T) {
	t.Parallel()
	_, err := openaicompat.NewClient("", "key", "model")
	if err == nil {
		t.Fatal("expected error for empty baseURL, got nil")
	}
}

func TestNewClient_EmptyModel(t *testing.T) {
	t.Parallel()
	_, err := openaicompat.NewClient("http://localhost:11434/v1", "key", "")
	if err == nil {
		t.Fatal("expected error for empty model, got nil")
	}
}

func TestNewClient_EmptyAPIKeyDefaultsToOllama(t *testing.T) {
	t.Parallel()
	// A server that records the Authorization header.
	var gotAuth string
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		gotAuth = r.Header.Get("Authorization")
		w.Header().Set("Content-Type", "application/json")
		w.Write(chatResponse("hello"))
	}))
	defer srv.Close()

	c, err := openaicompat.NewClient(srv.URL, "", "m")
	if err != nil {
		t.Fatalf("NewClient: %v", err)
	}
	if _, err := c.Generate(context.Background(), "hi"); err != nil {
		t.Fatalf("Generate: %v", err)
	}
	want := "Bearer ollama"
	if gotAuth != want {
		t.Errorf("Authorization header: got %q, want %q", gotAuth, want)
	}
}

// ---------------------------------------------------------------------------
// Generate — happy path
// ---------------------------------------------------------------------------

func TestGenerate_HappyPath(t *testing.T) {
	t.Parallel()

	wantContent := "Paris is the capital of France."
	var gotReqBody map[string]any

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		// Verify path.
		if r.URL.Path != "/chat/completions" {
			t.Errorf("unexpected path %q", r.URL.Path)
		}
		// Verify request body shape.
		if err := json.NewDecoder(r.Body).Decode(&gotReqBody); err != nil {
			t.Errorf("decode request body: %v", err)
		}
		w.Header().Set("Content-Type", "application/json")
		w.Write(chatResponse(wantContent))
	}))
	defer srv.Close()

	c, err := openaicompat.NewClient(srv.URL, "testkey", "gpt-test")
	if err != nil {
		t.Fatalf("NewClient: %v", err)
	}

	got, err := c.Generate(context.Background(), "What is the capital of France?")
	if err != nil {
		t.Fatalf("Generate returned error: %v", err)
	}
	if got != wantContent {
		t.Errorf("content: got %q, want %q", got, wantContent)
	}

	// Verify request body fields.
	if gotReqBody["model"] != "gpt-test" {
		t.Errorf("model in request: got %v", gotReqBody["model"])
	}
	msgs, _ := gotReqBody["messages"].([]any)
	if len(msgs) != 1 {
		t.Fatalf("messages length: got %d, want 1", len(msgs))
	}
	msg, _ := msgs[0].(map[string]any)
	if msg["role"] != "user" {
		t.Errorf("message role: got %v, want user", msg["role"])
	}
	if gotReqBody["stream"] != false {
		t.Errorf("stream field: got %v, want false", gotReqBody["stream"])
	}
}

// ---------------------------------------------------------------------------
// Generate — fail-loud paths
// ---------------------------------------------------------------------------

func TestGenerate_FailLoud_Non2xx(t *testing.T) {
	t.Parallel()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.Error(w, "internal server error", http.StatusInternalServerError)
	}))
	defer srv.Close()

	c, _ := openaicompat.NewClient(srv.URL, "k", "m")
	_, err := c.Generate(context.Background(), "prompt")
	if err == nil {
		t.Fatal("expected error on 500, got nil")
	}
}

func TestGenerate_FailLoud_MalformedJSON(t *testing.T) {
	t.Parallel()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		w.Write([]byte("{not valid json"))
	}))
	defer srv.Close()

	c, _ := openaicompat.NewClient(srv.URL, "k", "m")
	_, err := c.Generate(context.Background(), "prompt")
	if err == nil {
		t.Fatal("expected error on malformed JSON, got nil")
	}
}

func TestGenerate_FailLoud_EmptyChoices(t *testing.T) {
	t.Parallel()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		w.Write([]byte(`{"choices":[]}`))
	}))
	defer srv.Close()

	c, _ := openaicompat.NewClient(srv.URL, "k", "m")
	_, err := c.Generate(context.Background(), "prompt")
	if err == nil {
		t.Fatal("expected error on empty choices, got nil")
	}
}

func TestGenerate_FailLoud_EmptyContent(t *testing.T) {
	t.Parallel()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		w.Write(chatResponse(""))
	}))
	defer srv.Close()

	c, _ := openaicompat.NewClient(srv.URL, "k", "m")
	_, err := c.Generate(context.Background(), "prompt")
	if err == nil {
		t.Fatal("expected error on empty content, got nil")
	}
}

// ---------------------------------------------------------------------------
// Embed — happy path
// ---------------------------------------------------------------------------

func TestEmbed_HappyPath(t *testing.T) {
	t.Parallel()

	vec1 := []float64{0.1, 0.2, 0.3}
	vec2 := []float64{0.4, 0.5, 0.6}
	wantVecs := [][]float64{vec1, vec2}

	var gotReqBody map[string]any

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path != "/embeddings" {
			t.Errorf("unexpected path %q", r.URL.Path)
		}
		if err := json.NewDecoder(r.Body).Decode(&gotReqBody); err != nil {
			t.Errorf("decode request body: %v", err)
		}
		w.Header().Set("Content-Type", "application/json")
		w.Write(embedResponse(wantVecs))
	}))
	defer srv.Close()

	c, err := openaicompat.NewClient(srv.URL, "k", "embed-model")
	if err != nil {
		t.Fatalf("NewClient: %v", err)
	}

	inputs := []string{"hello world", "foo bar"}
	got, err := c.Embed(context.Background(), inputs)
	if err != nil {
		t.Fatalf("Embed returned error: %v", err)
	}

	if len(got) != len(wantVecs) {
		t.Fatalf("returned %d vectors, want %d", len(got), len(wantVecs))
	}
	for i, wv := range wantVecs {
		if len(got[i]) != len(wv) {
			t.Errorf("vector[%d] length: got %d, want %d", i, len(got[i]), len(wv))
			continue
		}
		for j, f := range wv {
			if got[i][j] != f {
				t.Errorf("vector[%d][%d]: got %v, want %v", i, j, got[i][j], f)
			}
		}
	}

	// Verify request shape.
	inArr, _ := gotReqBody["input"].([]any)
	if len(inArr) != 2 {
		t.Errorf("request input length: got %d, want 2", len(inArr))
	}
}

// ---------------------------------------------------------------------------
// Embed — fail-loud paths
// ---------------------------------------------------------------------------

func TestEmbed_FailLoud_Non2xx(t *testing.T) {
	t.Parallel()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.Error(w, "bad request", http.StatusBadRequest)
	}))
	defer srv.Close()

	c, _ := openaicompat.NewClient(srv.URL, "k", "m")
	_, err := c.Embed(context.Background(), []string{"x"})
	if err == nil {
		t.Fatal("expected error on 400, got nil")
	}
}

func TestEmbed_FailLoud_MalformedJSON(t *testing.T) {
	t.Parallel()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		w.Write([]byte("not-json"))
	}))
	defer srv.Close()

	c, _ := openaicompat.NewClient(srv.URL, "k", "m")
	_, err := c.Embed(context.Background(), []string{"x"})
	if err == nil {
		t.Fatal("expected error on malformed JSON, got nil")
	}
}

func TestEmbed_FailLoud_CountMismatch(t *testing.T) {
	t.Parallel()
	// Return 1 vector when 2 were requested.
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		w.Write(embedResponse([][]float64{{1.0, 2.0}}))
	}))
	defer srv.Close()

	c, _ := openaicompat.NewClient(srv.URL, "k", "m")
	_, err := c.Embed(context.Background(), []string{"a", "b"})
	if err == nil {
		t.Fatal("expected error on count mismatch (requested 2, got 1), got nil")
	}
}
