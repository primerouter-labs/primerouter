//! Typed public ABI v1 operations over the MessagePack compatibility ABI.
use crate::{RuntimeError, Session};
use primerouter_compat_contract::{
    Failure, Reply,
    auxiliary::{
        ConfigValidate, ConfigValidateInput, ConfigValidationReport, ResetScope, ResetScopeInput,
        ResetScopeOutput,
    },
    operation::Operation,
};

impl Session {
    /// Invoke a typed ABI v1 operation by reference, retaining this session for further calls.
    /// Transport/serialization failures remain distinct from module failures so hosts can preserve
    /// their error-code mapping.
    pub fn call_typed<O: Operation>(
        &mut self,
        input: &O::Input,
    ) -> Result<Result<O::Output, Failure>, RuntimeError> {
        Ok(decode(self.call_output::<O::Output, _>(O::NAME, input)?))
    }

    /// Invoke a typed ABI v1 operation taking ownership of the input so large owned payloads are
    /// dropped before guest execution begins.
    pub fn call_typed_owned<O: Operation>(
        &mut self,
        input: O::Input,
    ) -> Result<Result<O::Output, Failure>, RuntimeError> {
        Ok(decode(self.call_output::<O::Output, _>(O::NAME, input)?))
    }

    /// Execute the final typed ABI v1 operation on this session and retire its guest pages.
    pub fn finish_call_typed<O: Operation>(
        &mut self,
        input: &O::Input,
    ) -> Result<Result<O::Output, Failure>, RuntimeError> {
        Ok(decode(self.finish_call::<O::Output, _>(O::NAME, input)?))
    }

    /// Execute the final typed ABI v1 operation taking ownership of the input and retiring pages.
    pub fn finish_call_typed_owned<O: Operation>(
        &mut self,
        input: O::Input,
    ) -> Result<Result<O::Output, Failure>, RuntimeError> {
        Ok(decode(self.finish_call::<O::Output, _>(O::NAME, input)?))
    }

    /// Validate the module's auto-bound compiled configuration once at load time (`config.validate`).
    pub fn validate_config(&mut self) -> Result<Result<ConfigValidationReport, Failure>, RuntimeError> {
        self.call_typed::<ConfigValidate>(&ConfigValidateInput {})
    }

    /// Reset per-scope counters/caches inside a pooled session (`config.reset_scope`).
    pub fn reset_scope(
        &mut self,
        scope_id: impl Into<String>,
    ) -> Result<Result<ResetScopeOutput, Failure>, RuntimeError> {
        self.call_typed::<ResetScope>(&ResetScopeInput {
            scope_id: scope_id.into(),
        })
    }
}

fn decode<T>(reply: Reply<T>) -> Result<T, Failure> {
    match reply {
        Reply::Ok { value } => Ok(value),
        Reply::Error { error } => Err(error),
    }
}
