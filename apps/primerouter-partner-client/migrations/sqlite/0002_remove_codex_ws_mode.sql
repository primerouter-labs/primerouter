-- Transport selection belongs to Worker; account preferences are retired.
ALTER TABLE account_configuration_intent DROP COLUMN codex_ws_mode;
