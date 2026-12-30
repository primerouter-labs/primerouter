import { invoke, isTauri } from "@tauri-apps/api/core";
import {
  DESKTOP_TOOL_ACTION_KIND,
  DESKTOP_TOOL_DOCUMENT,
  type DesktopTool,
  type DesktopToolDocumentPrimary,
  type DesktopToolEditorAction,
  type DesktopToolEndpointKind,
  type DesktopToolLaunchAgent,
  type DesktopToolLaunchStatus,
  type DesktopToolOperation,
} from "../constants/domain";

export type { DesktopTool };
export type LaunchAgent = DesktopToolLaunchAgent;
export type LaunchAgentStatus = DesktopToolLaunchStatus;
export type LaunchAgentResult = { agent: LaunchAgent; status: LaunchAgentStatus };
export const launchIsolatedAgent = (credential: string, agent: LaunchAgent, programTitle: string, pickIfMissing = false, forcePick = false) => invoke<LaunchAgentResult | null>("desktop_agent_launch", { request: { credential, agent, programTitle, pickIfMissing, forcePick } });
export type ConfigDocument = DesktopToolDocumentPrimary | { DESKTOP_PROFILE: string };
export type EndpointKind = DesktopToolEndpointKind;
export type EditorAction = DesktopToolEditorAction;
export type NativeProvider = { id: string; name: string; active: boolean; saved: boolean; addresses: string[]; protocol: string | null; endpointKind: EndpointKind; configuration?: { path: string; revision: string; backupAt: number | null } | null };
export type NativeSetting = { label: string; field: string; value: string | null };
export type CodexSettings = { standaloneWebSearch: boolean | null; unifiedHistory: boolean; contextWindow: string | null; compactThreshold: string | null; model: string | null; reasoningEffort: string | null };
export type ProviderCatalog = { tool: DesktopTool; connectionName: string; path: string; revision: string; providers: NativeProvider[]; backupAt: number | null; writeModelCatalog: boolean | null; codexSettings: CodexSettings | null; settings: NativeSetting[] };
export type ProviderAction =
  | { kind: typeof DESKTOP_TOOL_ACTION_KIND.CONNECT; preserveOfficialLogin: boolean; standaloneWebSearch?: boolean; writeModelCatalog?: boolean }
  | { kind: typeof DESKTOP_TOOL_ACTION_KIND.SWITCH; id: string; preserveOfficialLogin: boolean; standaloneWebSearch?: boolean; writeModelCatalog?: boolean }
  | { kind: typeof DESKTOP_TOOL_ACTION_KIND.DELETE; id: string }
  | { kind: typeof DESKTOP_TOOL_ACTION_KIND.EDIT; text: string }
  | { kind: typeof DESKTOP_TOOL_ACTION_KIND.OFFICIAL_LOGIN; enabled: boolean }
  | { kind: typeof DESKTOP_TOOL_ACTION_KIND.STANDALONE_WEB_SEARCH; enabled: boolean }
  | { kind: typeof DESKTOP_TOOL_ACTION_KIND.WRITE_MODEL_CATALOG; enabled: boolean }
  | { kind: typeof DESKTOP_TOOL_ACTION_KIND.UNIFIED_HISTORY; enabled: boolean; migrateExisting: boolean }
  | { kind: typeof DESKTOP_TOOL_ACTION_KIND.OFFICIAL };
export type ToolConfigChange = { field: string; before: string | null; after: string | null; secret: boolean };
export type ToolConfigPreview = { token: string; tool: DesktopTool; operation: DesktopToolOperation; path: string; changes: ToolConfigChange[]; hasChanges: boolean; backupAt: number | null };
export type ToolConfigApplied = { tool: DesktopTool; operation: ToolConfigPreview["operation"]; path: string; changed: boolean; backupAt: number | null };
export type ConfigDiagnostic = { line: number; column: number };
export type ConfigEditResult = { text: string; diagnostic: ConfigDiagnostic | null };
export const desktopToolConfigAvailable = () => isTauri();
export const providerCatalog = (credential: string, tool: DesktopTool) => invoke<ProviderCatalog>("desktop_tool_provider_catalog", { credential, tool });
export const previewProvider = (credential: string, tool: DesktopTool, expectedRevision: string, action: ProviderAction, document: ConfigDocument = DESKTOP_TOOL_DOCUMENT.PRIMARY) => invoke<ToolConfigPreview>("desktop_tool_provider_preview", { request: { credential, tool, document, expectedRevision, action } });
export const editNativeConfig = (credential: string, tool: DesktopTool, document: ConfigDocument, expectedRevision: string, action: EditorAction, text: string | null = null) => invoke<ConfigEditResult>("desktop_tool_config_editor", { request: { credential, tool, document, expectedRevision, action, text } });
export const previewToolRestore = (credential: string, tool: DesktopTool, document: ConfigDocument = DESKTOP_TOOL_DOCUMENT.PRIMARY) => invoke<ToolConfigPreview>("desktop_tool_config_restore_preview", { credential, tool, document });
export const applyToolConfig = (credential: string, token: string) => invoke<ToolConfigApplied>("desktop_tool_config_apply", { credential, token });
