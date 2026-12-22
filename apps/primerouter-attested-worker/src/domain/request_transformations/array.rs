use serde_json::Value;
use std::collections::{HashMap, VecDeque};

pub(super) struct ArrayAlignment {
    pub pairs: Vec<Option<usize>>,
    pub added: Vec<usize>,
}

fn identity(value: &Value) -> Option<Vec<&str>> {
    let object = value.as_object()?;
    if let Some((field, id)) = [
        "call_id",
        "callId",
        "tool_use_id",
        "toolUseId",
        "tool_call_id",
        "id",
        "name",
    ]
    .into_iter()
    .find_map(|field| {
        object
            .get(field)
            .and_then(Value::as_str)
            .map(|value| (field, value))
    }) {
        return Some(vec![
            field,
            id,
            object
                .get("namespace")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        ]);
    }
    // Text and role can anchor a unique message whose encoding gains fields
    // such as annotations. The text remains a transient key, never receipt data.
    let role = object.get("role")?.as_str()?;
    let content = object.get("content")?;
    let mut key = vec!["message_text", role];
    if let Some(text) = content.as_str() {
        key.push(text);
    } else {
        key.extend(
            content
                .as_array()?
                .iter()
                .map(|block| block.get("text").and_then(Value::as_str))
                .collect::<Option<Vec<_>>>()?,
        );
    }
    (key.len() > 2).then_some(key)
}

fn compatible(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Object(left), Value::Object(right)) => {
            left.get("type") == right.get("type") && left.get("role") == right.get("role")
        }
        (Value::Array(_), Value::Array(_))
        | (Value::String(_), Value::String(_))
        | (Value::Number(_), Value::Number(_))
        | (Value::Bool(_), Value::Bool(_))
        | (Value::Null, Value::Null) => true,
        _ => false,
    }
}

pub(super) fn align(left: &[Value], right: &[Value]) -> ArrayAlignment {
    // References are transient matching keys. No values, IDs or hashes are
    // copied into the receipt. Equal duplicate values pair in occurrence order.
    let mut exact: HashMap<&Value, VecDeque<usize>> = HashMap::new();
    for (index, value) in right.iter().enumerate() {
        exact.entry(value).or_default().push_back(index);
    }
    let mut pairs = vec![None; left.len()];
    let mut used = vec![false; right.len()];
    for (index, value) in left.iter().enumerate() {
        if let Some(target) = exact.get_mut(value).and_then(VecDeque::pop_front) {
            pairs[index] = Some(target);
            used[target] = true;
        }
    }
    let mut sources: HashMap<Vec<&str>, Vec<usize>> = HashMap::new();
    let mut targets: HashMap<Vec<&str>, Vec<usize>> = HashMap::new();
    for (index, value) in left
        .iter()
        .enumerate()
        .filter(|(index, _)| pairs[*index].is_none())
    {
        if let Some(key) = identity(value) {
            sources.entry(key).or_default().push(index);
        }
    }
    for (index, value) in right.iter().enumerate().filter(|(index, _)| !used[*index]) {
        if let Some(key) = identity(value) {
            targets.entry(key).or_default().push(index);
        }
    }
    for (key, indices) in sources {
        if indices.len() == 1
            && let Some(targets) = targets.get(&key).filter(|indices| indices.len() == 1)
        {
            pairs[indices[0]] = Some(targets[0]);
            used[targets[0]] = true;
        }
    }
    // Positional comparison is only a final fallback for compatible unpaired
    // slots. Unequal unmatched counts are additions/removals, not guessed lineage.
    if pairs.iter().filter(|pair| pair.is_none()).count()
        == used.iter().filter(|used| !**used).count()
    {
        for index in 0..left.len().min(right.len()) {
            if pairs[index].is_none() && !used[index] && compatible(&left[index], &right[index]) {
                pairs[index] = Some(index);
                used[index] = true;
            }
        }
    }
    ArrayAlignment {
        pairs,
        added: used
            .iter()
            .enumerate()
            .filter_map(|(index, used)| (!used).then_some(index))
            .collect(),
    }
}
