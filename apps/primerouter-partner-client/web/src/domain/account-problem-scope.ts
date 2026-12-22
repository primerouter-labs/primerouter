import type { PartnerLlmAccountProblem } from "../api";
import type { Translate } from "./llm-provider";

export function accountProblemScopeLabel(
  problem: Pick<PartnerLlmAccountProblem, "scopeType" | "scopeKey" | "model">,
  t: Translate,
) {
  const capability = problem.scopeKey === "images.generations" ? t("accounts:errorScopeImages") : problem.scopeKey ?? "";
  switch (problem.scopeType) {
    case "MODEL": return t("accounts:errorScopeModel", { model: problem.scopeKey ?? problem.model ?? "" });
    case "MODEL_FAMILY": return t("accounts:errorScopeFamily", { family: problem.scopeKey?.split(":").pop() ?? "" });
    case "CAPABILITY": return t("accounts:errorScopeCapability", { capability });
    case "MODEL_CAPABILITY": return t("accounts:errorScopeModelCapability", { model: problem.model ?? "", capability });
    case "ACCOUNT": return t("accounts:errorScopeAccount");
  }
}
