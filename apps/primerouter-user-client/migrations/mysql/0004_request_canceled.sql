ALTER TABLE client_request_record
    DROP CHECK chk_client_request_record_status,
    ADD CONSTRAINT chk_client_request_record_status
        CHECK (status IN ('in_progress', 'succeeded', 'failed', 'canceled'));
