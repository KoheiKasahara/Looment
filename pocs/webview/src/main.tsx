import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import "./preview.css";

declare global {
  interface Window {
    __MOMENTIA_SELF_CHECK__?: boolean;
  }
}

const PREVIEW_ID = "synthetic-preview";

async function mustReject(command: string, args?: Record<string, string>) {
  try {
    await invoke(command, args);
  } catch {
    return;
  }
  throw new Error("An unsupported request succeeded");
}

async function verifyPreview(src: string) {
  const image = new Image();
  image.src = src;
  await image.decode();
  if (image.naturalWidth !== 96 || image.naturalHeight !== 64) {
    throw new Error("Unexpected synthetic fixture dimensions");
  }
}

function App() {
  const [preview, setPreview] = useState<string>();
  const [failed, setFailed] = useState(false);

  async function loadPreview() {
    try {
      setFailed(false);
      const url = await invoke<string>("preview", { id: PREVIEW_ID });
      await verifyPreview(url);
      setPreview(url);
      if (window.__MOMENTIA_SELF_CHECK__) {
        for (const id of ["unknown-id", "../outside.png", "C:\\outside.png", "https://invalid.invalid/"]) {
          await mustReject("preview", { id });
        }
        await mustReject("preview");
        await mustReject("unsupported_command");
        await mustReject("plugin:app|version");

        // With CSP in effect this rejects before any network request.
        await mustRejectExternalFetch();
        window.location.assign("https://invalid.invalid/");
        await new Promise((resolve) => window.setTimeout(resolve, 250));
        if (window.location.origin !== "https://tauri.localhost") {
          throw new Error("Top-level navigation left the local origin");
        }
        document.title = "Momentia check passed";
      }
    } catch {
      setFailed(true);
      document.title = "Momentia check failed";
    }
  }

  useEffect(() => {
    if (window.__MOMENTIA_SELF_CHECK__) {
      void loadPreview();
    }
  }, []);

  return (
    <main>
      <h1>合成画像プレビュー</h1>
      <button onClick={() => void loadPreview()} type="button">プレビューを開く</button>
      {failed && <p role="alert">プレビューを開けませんでした。</p>}
      {preview && <img src={preview} width="288" height="192" alt="合成画像のプレビュー" />}
    </main>
  );
}

async function mustRejectExternalFetch() {
  const violation = new Promise<string>((resolve) => {
    document.addEventListener("securitypolicyviolation", (event) => resolve(event.effectiveDirective), {
      once: true,
    });
  });
  try {
    await fetch("https://invalid.invalid/", { signal: AbortSignal.timeout(1000) });
  } catch {
    const directive = await Promise.race([
      violation,
      new Promise<undefined>((resolve) => window.setTimeout(resolve, 1000)),
    ]);
    if (directive === "connect-src") {
      return;
    }
  }
  throw new Error("CSP did not block the external fetch");
}

const root = document.getElementById("root");
if (!root) {
  throw new Error("The preview mount point is missing");
}

createRoot(root).render(<App />);
