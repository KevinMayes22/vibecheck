import { useState } from "react";
import { ExternalLink, KeyRound, Lock } from "lucide-react";
import type { AccessPrompt as Access } from "../store";
import { CAPTION, FIELD } from "../ui";
import { Button } from "./Button";

interface Props {
  access: Access;
  modelName: string;
  busy: boolean;
  onOpenPage: () => void;
  onSaveAndRetry: (token: string) => void;
  onCancel: () => void;
}

/** Terms / token prompt shown when Hugging Face answers 401/403 (PLAN section 3). */
export function AccessPrompt({ access, modelName, busy, onOpenPage, onSaveAndRetry, onCancel }: Props) {
  // A rejected token goes straight to the field; otherwise "Enter token" opens it.
  const [entering, setEntering] = useState(access.tokenSent);
  const [token, setToken] = useState("");
  const host = access.pageUrl.replace(/^https?:\/\//, "");
  return (
    <section aria-label="Hugging Face access" className="grid gap-3 border-l border-bone-500 py-1 pl-4">
      <div className="flex items-start gap-2">
        <Lock aria-hidden size={16} strokeWidth={1.75} className="mt-0.5 text-bone-300" />
        <div className="min-w-0 grow">
          <b className="font-medium">
            {access.tokenSent
              ? `Hugging Face rejected your token for ${modelName}`
              : `${modelName} requires accepting its terms on Hugging Face`}
          </b>
          <div className="truncate text-meta text-bone-500">{host}</div>
        </div>
        <Button onClick={onOpenPage}>
          <ExternalLink aria-hidden size={14} strokeWidth={1.75} />
          Open model page
        </Button>
        {!entering && (
          <Button variant="primary" onClick={() => setEntering(true)}>
            Enter token
          </Button>
        )}
      </div>
      {entering && (
        <form
          className="grid gap-1.5"
          onSubmit={(e) => {
            e.preventDefault();
            if (token.trim()) onSaveAndRetry(token.trim());
          }}
        >
          <label htmlFor="hf-token" className={CAPTION}>
            Hugging Face token
          </label>
          <div className="flex items-center gap-2">
            <div className={`${FIELD} grow`}>
              <KeyRound aria-hidden size={14} strokeWidth={1.75} className="text-bone-500" />
              <input
                id="hf-token"
                type="password"
                autoComplete="off"
                spellCheck={false}
                autoFocus
                value={token}
                onChange={(e) => setToken(e.target.value)}
                placeholder="hf_…"
                className="min-w-0 grow bg-transparent tabular-nums outline-none placeholder:text-bone-500 focus-visible:outline-none"
              />
            </div>
            <Button variant="primary" type="submit" disabled={busy || token.trim() === ""}>
              Save and retry
            </Button>
            <Button variant="ghost" onClick={onCancel}>
              Cancel
            </Button>
          </div>
          <span className="max-w-[62ch] text-meta text-bone-500">
            Stored in Windows Credential Manager. Sent only to huggingface.co, never logged.
          </span>
        </form>
      )}
    </section>
  );
}
