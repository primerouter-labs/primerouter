use uuid::Uuid;

pub fn new_request_id() -> String {
    Uuid::now_v7().to_string()
}

pub fn new_protocol_response_id(prefix: &str) -> String {
    format!("{}_{}", prefix, Uuid::now_v7())
}
