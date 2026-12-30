import type { PartnerLlmAccountProblem } from "../api";
import { ACCOUNT_PROBLEM_CAPABILITY_KEY, ACCOUNT_PROBLEM_SCOPE_TYPE } from "../constants/domain";
import type { Translate } from "./llm-provider";

export function accountProblemScopeLabel(
  problem: Pick<PartnerLlmAccountProblem, "scopeType" | "scopeKey" | "model">,
  t: Translate,
) {
  const capability = problem.scopeKey === ACCOUNT_PROBLEM_CAPABILITY_KEY.IMAGES_GENERATIONS
    ? t("accounts:errorScopeImages")
    : problem.scopeKey ?? "";
  switch (problem.scopeType) {
    case ACCOUNT_PROBLEM_SCOPE_TYPE.MODEL: return t("accounts:errorScopeModel", { model: problem.scopeKey ?? problem.model ?? "" });
    case ACCOUNT_PROBLEM_SCOPE_TYPE.MODEL_FAMILY: return t("accounts:errorScopeFamily", { family: problem.scopeKey?.split(":").pop() ?? "" });
    case ACCOUNT_PROBLEM_SCOPE_TYPE.CAPABILITY: return t("accounts:errorScopeCapability", { capability });
    case ACCOUNT_PROBLEM_SCOPE_TYPE.MODEL_CAPABILITY: return t("accounts:errorScopeModelCapability", { model: problem.model ?? "", capability });
    case ACCOUNT_PROBLEM_SCOPE_TYPE.ACCOUNT: return t("accounts:errorScopeAccount");
  }
}
