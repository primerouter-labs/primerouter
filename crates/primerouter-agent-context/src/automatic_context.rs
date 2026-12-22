use quick_xml::{Reader, events::Event};

pub fn open_length(text: &str) -> Option<usize> {
    let mut reader = Reader::from_str(text);
    matches!(reader.read_event(), Ok(Event::Start(event)) if event.name().as_ref() == b"system-reminder")
        .then(|| reader.buffer_position() as usize)
}

pub fn end(text: &str) -> Option<usize> {
    let mut offset = open_length(text)?;
    let mut depth = 1usize;
    let close = "</system-reminder>";
    // Only envelope delimiters are structural; payloads can contain arbitrary code.
    while let Some(position) = text[offset..].find('<') {
        let start = offset + position;
        let candidate = &text[start..];
        if candidate.starts_with(close) {
            offset = start + close.len();
            depth -= 1;
            if depth == 0 {
                return Some(offset);
            }
        } else if candidate.starts_with("<system-reminder")
            && let Some(length) = open_length(candidate)
        {
            depth += 1;
            offset = start + length;
        } else {
            offset = start + 1;
        }
    }
    None
}

pub fn split(text: &str) -> Vec<(bool, &str)> {
    let mut parts = Vec::new();
    let mut plain_start = 0;
    let mut offset = 0;
    while let Some(position) = text[offset..].find("<system-reminder") {
        let start = offset + position;
        if is_quoted(&text[plain_start..], start - plain_start)
            || open_length(&text[start..]).is_none()
        {
            offset = start + "<system-reminder".len();
            continue;
        }
        if !text[plain_start..start].trim().is_empty() {
            parts.push((false, &text[plain_start..start]));
        }
        if let Some(length) = end(&text[start..]) {
            offset = start + length;
            parts.push((true, &text[start..offset]));
            plain_start = offset;
        } else {
            // Keep a real unclosed root separate so callers can classify its identity.
            parts.push((false, &text[start..]));
            return parts;
        }
    }
    if !text[plain_start..].trim().is_empty() {
        parts.push((false, &text[plain_start..]));
    }
    parts
}

pub fn is_quoted(text: &str, position: usize) -> bool {
    let mut fence: Option<(u8, usize)> = None;
    for line in text[..position].lines() {
        let line = line.trim_start();
        let Some(marker @ (b'`' | b'~')) = line.as_bytes().first().copied() else {
            continue;
        };
        let length = line.bytes().take_while(|byte| *byte == marker).count();
        if length >= 3 {
            match fence {
                Some((open, count)) if open == marker && length >= count => fence = None,
                None => fence = Some((marker, length)),
                _ => {}
            }
        }
    }
    fence.is_some()
        || text[..position]
            .rsplit('\n')
            .next()
            .unwrap_or_default()
            .bytes()
            .filter(|byte| *byte == b'`')
            .count()
            % 2
            == 1
}
