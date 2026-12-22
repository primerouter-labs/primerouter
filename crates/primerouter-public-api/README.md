# Public request boundary

`PublicProtocolContract::validate_envelope` admits only JSON objects with a
nonblank string `model` and an optional boolean/null `stream`. Responses WebSocket
events also need a nonblank string `type`; a nested `response` object is checked
as the effective payload. A session resolves model inheritance before admission.
The boundary preserves every field and value. Transport framing/body limits,
route/model/channel/plan authorization, input moderation and actual converter
constraints are separate responsibilities of the consuming application.

`admit_public_request_with_contract` returns an `AdmittedPublicRequest` with
the pinned document. `PublicRequestValidationError::bind(status)` attaches the
host's existing `ApiStatus` using the common error contract. Its safe parameters
are exported in `PUBLIC_REQUEST_DIAGNOSTIC_PARAMETERS`; the typed source chain
contains the envelope diagnostic rather than a request instance.

The embedded and Relay-distributed SDK documents are research inputs. Explicit
`diagnose_sdk_request` returns SDK conformity, rule paths/branches, document
digest and truncation. It never changes admission, mutates input or logs request
contents. Findings are bounded to 64 entries after at most 4096 inspected library
errors; paths are bounded to 1024 bytes. Array indexes and SDK-defined field names
remain, while caller-chosen dictionary keys become `<field>`. Library Display
and Debug representations, request values and schema fragments are not exported.

Remote document loading verifies exact SHA-256 digests, supported operations/dialect,
local references, size and nesting before pinning a snapshot.
A published deep SDK rule can change diagnostics; it cannot add an admission rule.
Changing the envelope contract requires an explicit implementation change in
this crate and coordinated consumer updates. No legacy deep-validation switch
or old validator facade is provided.
