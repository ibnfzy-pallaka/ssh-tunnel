import { useEffect, useRef, useState } from "react";
import type { PendingAuthPrompt } from "../types/ssh";

interface AuthPromptModalProps {
  prompt: PendingAuthPrompt | null;
  onSubmit: (promptId: string, secret: string) => Promise<void>;
  onCancel: (promptId: string) => Promise<void>;
}

export function AuthPromptModal({
  prompt,
  onSubmit,
  onCancel,
}: AuthPromptModalProps) {
  const [value, setValue] = useState("");
  const [showSecret, setShowSecret] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    setValue("");
    setShowSecret(false);
    setSubmitting(false);
    if (prompt) {
      window.setTimeout(() => {
        inputRef.current?.focus();
      }, 30);
    }
  }, [prompt?.id]);

  if (!prompt) return null;

  const isYesNo = prompt.prompt.toLowerCase().includes("(yes/no");

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (submitting) return;
    setSubmitting(true);
    try {
      await onSubmit(prompt.id, value);
    } finally {
      setSubmitting(false);
    }
  };

  const handleQuickReply = async (reply: string) => {
    if (submitting) return;
    setSubmitting(true);
    try {
      await onSubmit(prompt.id, reply);
    } finally {
      setSubmitting(false);
    }
  };

  const handleCancel = async () => {
    if (submitting) return;
    setSubmitting(true);
    try {
      await onCancel(prompt.id);
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div
      className="modal-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label="SSH Authentication Required"
    >
      <div className="modal modal-sm">
        <div className="modal-header">
          <div>
            <h2>SSH Authentication</h2>
            <p className="modal-subtitle mono">{prompt.host}</p>
          </div>
          <button
            type="button"
            className="btn btn-ghost btn-sm"
            onClick={() => void handleCancel()}
            disabled={submitting}
          >
            Cancel
          </button>
        </div>

        <form onSubmit={(e) => void handleSubmit(e)}>
          <div className="modal-body" style={{ display: "grid", gap: "12px" }}>
            <div className="mono" style={{ fontSize: "13px", lineHeight: 1.5 }}>
              {prompt.prompt}
            </div>

            {isYesNo ? (
              <div style={{ display: "flex", gap: "8px", justifyContent: "flex-end" }}>
                <button
                  type="button"
                  className="btn btn-ghost"
                  onClick={() => void handleQuickReply("no")}
                  disabled={submitting}
                >
                  No
                </button>
                <button
                  type="button"
                  className="btn btn-primary"
                  onClick={() => void handleQuickReply("yes")}
                  disabled={submitting}
                >
                  Yes, Continue
                </button>
              </div>
            ) : (
              <>
                <div style={{ display: "flex", gap: "8px", alignItems: "center" }}>
                  <input
                    ref={inputRef}
                    type={prompt.isSecret && !showSecret ? "password" : "text"}
                    className="input"
                    style={{ flex: 1 }}
                    value={value}
                    onChange={(e) => setValue(e.target.value)}
                    placeholder={
                      prompt.isSecret
                        ? "Masukkan password atau passphrase..."
                        : "Masukkan jawaban..."
                    }
                    autoComplete="off"
                    disabled={submitting}
                  />
                  {prompt.isSecret && (
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      onClick={() => setShowSecret((prev) => !prev)}
                      disabled={submitting}
                    >
                      {showSecret ? "Hide" : "Show"}
                    </button>
                  )}
                </div>

                <div
                  className="modal-footer"
                  style={{ padding: 0, borderTop: "none", justifyContent: "flex-end" }}
                >
                  <button
                    type="button"
                    className="btn btn-ghost"
                    onClick={() => void handleCancel()}
                    disabled={submitting}
                  >
                    Cancel
                  </button>
                  <button
                    type="submit"
                    className="btn btn-primary"
                    disabled={submitting}
                  >
                    {submitting ? "Sending..." : "Authenticate"}
                  </button>
                </div>
              </>
            )}
          </div>
        </form>
      </div>
    </div>
  );
}
