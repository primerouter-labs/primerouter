# Error contracts

`ApiStatus` and `ErrorContract` derive from declarations owned by each module.
Business codes keep their allocated numeric identities; there is no extra module
field. `ApiStatus` declares copyable status enums. `ErrorContract` declares data
carrying error enums/structs and exports only explicitly marked safe parameters.

```rust,ignore
#[derive(Debug, primerouter_error_contract::ErrorContract)]
enum DownloadError {
    #[error_contract(http = 502, biz = 360003, code = "UPDATE_NETWORK_FAILED", message = "Update network request failed")]
    Network {
        #[error_param(name = "httpStatus")]
        http_status: Option<u16>,
        #[error_source]
        cause: primerouter_error_contract::ErrorCause,
    },
}
```

A declaration may instead reference `#[error_contract(status = LocalStatus::Variant)]`
or delegate a one-field wrapper with `#[error_contract(delegate)]`. Delegation
preserves the underlying identity. An explicit new business conclusion uses a new
declaration and retains the attempts in `FailureRecord.causes`.

`ErrorContract::failure_record()` produces the durable camelCase JSON structure:
`identity`, optional `params` object, optional `contexts` array and optional
recursive `causes`. Missing optional collections read as empty. Contexts contain
`operation`, and optional `phase`, `requestId`, `attemptId`; they reference existing
correlation identities and never generate a second trace ID.

`ErrorCause::typed(error)` retains both the real `Error::source` and the typed
safe record. `ErrorCause::source(error)` retains a library error chain locally.
`ErrorCause::message` is for explicit local validation explanations. None of
these automatically exports source text, credentials, URLs, or private paths.
Only annotated primitive parameters enter the public/durable contract.
`ErrorContractExt::at_operation` adds context without changing identity.

Each derive implements `ErrorCatalog::DEFINITIONS`; status references/delegates
do not redeclare their owners. The private manifest exporter adds repository,
fixed revision and source hashes. This crate contains no product translation
catalogue or cross-service scanner. Remote identities validate wire structure;
they do not consult an installed product's possibly older translation catalogue.
Authentication and signed transport continue to establish remote provenance.
