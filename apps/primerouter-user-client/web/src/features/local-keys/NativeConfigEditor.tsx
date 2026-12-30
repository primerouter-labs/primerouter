import { clientErrorPresentation, type ClientErrorPresentation } from "../../shared/api/errors";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import CodeMirror from "@uiw/react-codemirror";
import { StreamLanguage, defaultHighlightStyle, syntaxHighlighting } from "@codemirror/language";
import { toml } from "@codemirror/legacy-modes/mode/toml";
import { json } from "@codemirror/legacy-modes/mode/javascript";
import { EditorView } from "@codemirror/view";
import { setDiagnostics } from "@codemirror/lint";
import { Check, Copy, FileCode2, Gauge, Loader2, RotateCcw, TriangleAlert } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "../../components/ui/button";
import { cn } from "../../lib/utils";
import { editNativeConfig, type ConfigDiagnostic, type ConfigDocument, type DesktopTool, type EditorAction } from "../../shared/api/desktop-tool-config";
import { DESKTOP_TOOL, DESKTOP_TOOL_EDITOR_ACTION } from "../../shared/constants/domain";

const tomlLanguage = StreamLanguage.define(toml);
const jsonLanguage = StreamLanguage.define(json);
const theme = EditorView.theme({
  "&": { backgroundColor: "var(--background)", color: "var(--foreground)", fontSize: "13px" },
  "&.cm-focused": { outline: "none" },
  ".cm-content": { fontFamily: "ui-monospace, SFMono-Regular, Menlo, Consolas, monospace", padding: "12px 0", lineHeight: "1.7", caretColor: "var(--foreground)" },
  ".cm-gutters": { backgroundColor: "var(--muted)", color: "var(--muted-foreground)", borderRight: "1px solid var(--border)" },
  ".cm-activeLine, .cm-activeLineGutter": { backgroundColor: "color-mix(in oklab, var(--primary) 5%, transparent)" },
  ".cm-scroller": { overflow: "auto" },
  "&.cm-focused .cm-selectionBackground, .cm-selectionBackground": { backgroundColor: "color-mix(in oklab, var(--primary) 18%, transparent) !important" },
  ".cm-tooltip": { backgroundColor: "var(--popover)", color: "var(--popover-foreground)", border: "1px solid var(--border)" },
});

export function NativeConfigEditor({ credential, tool, document, revision, filename, update, pending, onValidityChange, editor }: {
  editor: typeof editNativeConfig;
  credential: string; revision: string; update: (text: string) => void;
  tool: DesktopTool; document: ConfigDocument; filename: string;
  pending: boolean; onValidityChange: (valid: boolean) => void;
}) {
  const { t } = useTranslation("app");
  const [text, setText] = useState("");
  const [checking, setChecking] = useState(true);
  const [problem, setProblem] = useState<ConfigDiagnostic | null>(null);
  const [error, setError] = useState<ClientErrorPresentation | null>(null);
  const [copied, setCopied] = useState(false);
  const sequence = useRef(0);
  const updateRef = useRef(update);
  const editorRef = useRef<EditorView | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  updateRef.current = update;
  const valid = !checking && !problem && !error;
  const format = tool === DESKTOP_TOOL.CODEX ? "TOML" : "JSON";
  const message = problem ? t("configEditor.syntaxError", { format, line: problem.line, column: problem.column }) : error ? error.title : "";
  const extensions = useMemo(() => [tool === DESKTOP_TOOL.CODEX ? tomlLanguage : jsonLanguage, syntaxHighlighting(defaultHighlightStyle), theme], [tool]);

  const transform = useCallback(async (action: EditorAction, rawText: string | null = null) => {
    const current = ++sequence.current;
    setChecking(true); setError(null); setCopied(false);
    try {
      const result = await editor(credential, tool, document, revision, action, rawText);
      if (current !== sequence.current) return;
      setText(result.text); setProblem(result.diagnostic);
      if (!result.diagnostic) updateRef.current(result.text);
    } catch (cause) { if (current === sequence.current) setError(clientErrorPresentation(cause)); }
    finally { if (current === sequence.current) setChecking(false); }
  }, [credential, tool, document, revision, editor]);

  useEffect(() => {
    void transform(DESKTOP_TOOL_EDITOR_ACTION.READ);
    return () => { sequence.current++; if (timer.current) clearTimeout(timer.current); editorRef.current = null; };
  }, [transform]);

  useEffect(() => { onValidityChange(valid); }, [valid, onValidityChange]);

  const showDiagnostics = useCallback((view: EditorView) => {
    const line = view.state.doc.line(Math.min(problem?.line ?? 1, view.state.doc.lines));
    const column = Array.from(line.text).slice(0, Math.max(0, (problem?.column ?? 1) - 1)).join("").length;
    const from = Math.min(line.to, line.from + column);
    view.dispatch(setDiagnostics(view.state, problem ? [{ from, to: Math.min(line.to, from + 1), severity: "error", message }] : []));
  }, [message, problem]);

  useEffect(() => { if (editorRef.current) showDiagnostics(editorRef.current); }, [showDiagnostics]);

  function changeText(value: string) {
    setText(value); setChecking(true); setProblem(null); setError(null); sequence.current++;
    onValidityChange(false);
    if (timer.current) clearTimeout(timer.current);
    timer.current = setTimeout(() => { void transform(DESKTOP_TOOL_EDITOR_ACTION.PARSE, value); }, 350);
  }

  return <section className="space-y-3">
    <div className="flex items-center justify-between gap-3">
      <div className="flex items-center gap-2 text-sm font-medium"><FileCode2 className="size-4 text-muted-foreground" /><span className="font-mono">{filename}</span><span className="text-xs font-normal text-muted-foreground">{format}</span></div>
      {tool === DESKTOP_TOOL.CODEX || tool === DESKTOP_TOOL.CLAUDE ? <Button size="sm" variant="outline" disabled={pending || !valid} title={t(tool === DESKTOP_TOOL.CLAUDE ? "desktopTools.claudeMillionHint" : "desktopTools.millionHint")} onClick={() => void transform(DESKTOP_TOOL_EDITOR_ACTION.PRESET1M, text)}><Gauge className="size-3.5" />{t("desktopTools.millionPreset")}</Button> : null}
    </div>
    <div className="overflow-hidden rounded-md border">
      <div className="flex items-center justify-between gap-3 border-b bg-muted/35 px-3 py-2"><span className="text-xs text-muted-foreground">{t("configEditor.connectionConfig")}</span><div className="flex gap-1"><Button size="icon" variant="ghost" className="size-7" disabled={pending || checking} title={t("configEditor.reset")} aria-label={t("configEditor.reset")} onClick={() => void transform(DESKTOP_TOOL_EDITOR_ACTION.READ)}><RotateCcw className="size-3.5" /></Button><Button size="icon" variant="ghost" className="size-7" disabled={pending || !text} title={t("configEditor.copy")} aria-label={t("configEditor.copy")} onClick={() => void navigator.clipboard.writeText(text).then(() => setCopied(true)).catch(() => setCopied(false))}>{copied ? <Check className="size-3.5" /> : <Copy className="size-3.5" />}</Button></div></div>
      <CodeMirror value={text} height="400px" aria-label={filename} editable={!pending} extensions={extensions} onChange={changeText} onCreateEditor={view => { editorRef.current = view; showDiagnostics(view); }} basicSetup={{ lineNumbers: true, foldGutter: true, highlightActiveLine: true, bracketMatching: true, autocompletion: false }} />
    </div>
    <div className={cn("flex min-h-6 items-start gap-2 text-xs", message ? "text-destructive" : "text-muted-foreground")} role={message ? "alert" : "status"}>{checking ? <><Loader2 className="size-3.5 shrink-0 animate-spin" />{t("configEditor.checking")}</> : message ? <><TriangleAlert className="size-3.5 shrink-0" /><span>{message}</span></> : <><Check className="size-3.5 shrink-0 text-emerald-600" />{t("configEditor.valid", {format})}</>}</div>
  </section>;
}
