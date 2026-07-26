import { usePreferencesStore } from "@/modules/settings/preferences";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import type { SttProvider } from "../config";
import { type SttOptions, transcribeAudio } from "../lib/stt";
import { useChatStore } from "../store/chatStore";

const MIME_CANDIDATES = [
  "audio/webm;codecs=opus",
  "audio/webm",
  "audio/ogg;codecs=opus",
  "audio/mp4",
];

function pickMime(): string | undefined {
  if (typeof MediaRecorder === "undefined") return undefined;
  for (const m of MIME_CANDIDATES) {
    if (MediaRecorder.isTypeSupported(m)) return m;
  }
  return undefined;
}

function providerNeedsKey(provider: SttProvider): boolean {
  return provider !== "whispercpp";
}

function getApiKeyForStt(
  apiKeys: import("../lib/keyring").ProviderKeys,
  provider: SttProvider,
): string | null {
  if (provider === "openai") return apiKeys.openai;
  if (provider === "groq") return apiKeys.groq;
  return null;
}

type State = "idle" | "recording" | "transcribing";

export function useWhisperRecording({
  onResult,
}: {
  onResult: (text: string) => void;
}) {
  const apiKeys = useChatStore((s) => s.apiKeys);
  const sttProvider = usePreferencesStore((s) => s.sttProvider);
  const groqSttModel = usePreferencesStore((s) => s.groqSttModel);
  const whispercppBaseURL = usePreferencesStore((s) => s.whispercppBaseURL);
  const [state, setState] = useState<State>("idle");
  const recRef = useRef<MediaRecorder | null>(null);
  const chunksRef = useRef<Blob[]>([]);
  const streamRef = useRef<MediaStream | null>(null);
  // Every mount/replay gets a distinct generation. Async microphone and
  // transcription continuations may update UI only while their captured
  // generation is still current.
  const lifecycleGenerationRef = useRef(0);
  // `state` cannot guard the permission-await window because React has not
  // committed "recording" yet. Claim starts synchronously so rapid clicks (or
  // a freshly-created callback during the await) cannot launch a second flow.
  const nextStartOperationRef = useRef(0);
  const pendingStartOperationRef = useRef<number | null>(null);

  const needsKey = providerNeedsKey(sttProvider);
  const providerKey = needsKey ? getApiKeyForStt(apiKeys, sttProvider) : null;
  const hasKey = needsKey ? !!providerKey : true;

  const supported =
    typeof navigator !== "undefined" &&
    !!navigator.mediaDevices?.getUserMedia &&
    typeof MediaRecorder !== "undefined";

  const sttOptions = useMemo<SttOptions>(
    () => ({
      groqSttModel,
      whispercppBaseURL,
    }),
    [groqSttModel, whispercppBaseURL],
  );

  const teardownStream = useCallback(() => {
    streamRef.current?.getTracks().forEach((t) => {
      t.stop();
    });
    streamRef.current = null;
  }, []);

  const discardRecorder = useCallback(() => {
    const rec = recRef.current;
    recRef.current = null;
    if (rec) {
      rec.ondataavailable = null;
      rec.onstop = null;
      if (rec.state !== "inactive") rec.stop();
    }
    chunksRef.current = [];
  }, []);

  const stop = useCallback(() => {
    const rec = recRef.current;
    if (rec && rec.state !== "inactive") rec.stop();
  }, []);

  const start = useCallback(async () => {
    if (
      !supported ||
      !hasKey ||
      state !== "idle" ||
      recRef.current !== null ||
      pendingStartOperationRef.current !== null
    )
      return;
    const operation = nextStartOperationRef.current + 1;
    nextStartOperationRef.current = operation;
    pendingStartOperationRef.current = operation;
    const generation = lifecycleGenerationRef.current;
    const isCurrentGeneration = () =>
      generation !== 0 && lifecycleGenerationRef.current === generation;
    const ownsStart = () =>
      isCurrentGeneration() && pendingStartOperationRef.current === operation;
    const releaseStart = () => {
      if (pendingStartOperationRef.current === operation) {
        pendingStartOperationRef.current = null;
      }
    };
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
      if (!ownsStart()) {
        stream.getTracks().forEach((track) => {
          track.stop();
        });
        releaseStart();
        return;
      }
      streamRef.current = stream;
      const mimeType = pickMime();
      const rec = new MediaRecorder(
        stream,
        mimeType ? { mimeType } : undefined,
      );
      chunksRef.current = [];
      rec.ondataavailable = (e) => {
        if (e.data.size > 0) chunksRef.current.push(e.data);
      };
      rec.onstop = async () => {
        if (recRef.current === rec) recRef.current = null;
        const blob = new Blob(chunksRef.current, {
          type: rec.mimeType || "audio/webm",
        });
        chunksRef.current = [];
        teardownStream();
        if (!isCurrentGeneration()) return;
        if (blob.size === 0) {
          setState("idle");
          return;
        }
        setState("transcribing");
        try {
          const text = await transcribeAudio(
            blob,
            sttProvider,
            apiKeys,
            sttOptions,
          );
          if (isCurrentGeneration() && text.trim()) onResult(text.trim());
        } catch (e) {
          if (isCurrentGeneration()) {
            console.error("stt.transcribe", e);
            toast.error(
              e instanceof Error ? e.message : "Transcription failed",
            );
          }
        } finally {
          if (isCurrentGeneration()) setState("idle");
        }
      };
      recRef.current = rec;
      rec.start();
      setState("recording");
      // `recRef` now owns the single-flight guard synchronously, so releasing
      // the permission claim cannot reopen a duplicate window before the state
      // update commits.
      releaseStart();
    } catch (e) {
      const owned = pendingStartOperationRef.current === operation;
      if (owned) {
        discardRecorder();
        teardownStream();
      }
      releaseStart();
      if (!isCurrentGeneration() || !owned) return;
      console.error("stt.getUserMedia", e);
      toast.error("Microphone access failed");
      setState("idle");
    }
  }, [
    apiKeys,
    sttProvider,
    sttOptions,
    onResult,
    state,
    supported,
    hasKey,
    discardRecorder,
    teardownStream,
  ]);

  useEffect(() => {
    lifecycleGenerationRef.current += 1;
    return () => {
      // Invalidate every async continuation before releasing resources.
      lifecycleGenerationRef.current += 1;
      pendingStartOperationRef.current = null;
      discardRecorder();
      teardownStream();
    };
  }, [discardRecorder, teardownStream]);

  return {
    state,
    recording: state === "recording",
    transcribing: state === "transcribing",
    start,
    stop,
    supported,
    hasKey,
    sttProvider,
  };
}
