//! Git's pkt-line framing, as much as the proxy needs: reading the commands at
//! the head of a `git-receive-pack` request and writing short answers.

use magentos_domain::RefUpdate;

/// The flush packet that ends a section.
pub(crate) const FLUSH: &[u8] = b"0000";
/// The longest packet Git sends, header included.
const MAX_PACKET: usize = 65520;
/// The most bytes the command section of a push may take.
pub(crate) const MAX_COMMANDS_BYTES: usize = 64 * 1024;

/// The command section of a push: the refs to change and the client's
/// capabilities, and how many bytes of the body it took.
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct Commands {
    pub(crate) updates: Vec<RefUpdate>,
    pub(crate) capabilities: Vec<String>,
    pub(crate) length: usize,
}

impl Commands {
    pub(crate) fn has_capability(&self, name: &str) -> bool {
        self.capabilities
            .iter()
            .any(|capability| capability == name)
    }

    /// Whether the client reads a report of the push's outcome: version 2 of
    /// the report starts with the same lines as version 1.
    pub(crate) fn wants_report(&self) -> bool {
        self.has_capability("report-status") || self.has_capability("report-status-v2")
    }
}

/// Why the head of a push could not be read.
#[derive(Debug, Eq, PartialEq, thiserror::Error)]
pub(crate) enum PktLineError {
    #[error("the push request is not valid pkt-line framing")]
    Malformed,
    #[error("the push names too many refs")]
    TooLong,
    #[error("signed pushes and shallow clones cannot be pushed through Magentos")]
    Unsupported,
}

/// Encodes `payload` as one packet.
pub(crate) fn encode(payload: &[u8]) -> Vec<u8> {
    let mut packet = format!("{:04x}", payload.len() + 4).into_bytes();
    packet.extend_from_slice(payload);
    packet
}

/// Reads the command section at the start of `buffer`, or `None` when more
/// bytes are needed.
pub(crate) fn parse_commands(buffer: &[u8]) -> Result<Option<Commands>, PktLineError> {
    let mut offset = 0;
    let mut updates = Vec::new();
    let mut capabilities = Vec::new();
    loop {
        let Some(header) = buffer.get(offset..offset + 4) else {
            return incomplete(offset);
        };
        let length = std::str::from_utf8(header)
            .ok()
            .and_then(|header| usize::from_str_radix(header, 16).ok())
            .ok_or(PktLineError::Malformed)?;
        if length == 0 {
            return Ok(Some(Commands {
                updates,
                capabilities,
                length: offset + 4,
            }));
        }
        if !(5..=MAX_PACKET).contains(&length) {
            return Err(PktLineError::Malformed);
        }
        let Some(payload) = buffer.get(offset + 4..offset + length) else {
            return incomplete(offset + length);
        };
        let line = payload.strip_suffix(b"\n").unwrap_or(payload);
        let line = match line.iter().position(|byte| *byte == 0) {
            Some(nul) if updates.is_empty() => {
                let listed =
                    std::str::from_utf8(&line[nul + 1..]).map_err(|_| PktLineError::Malformed)?;
                capabilities = listed.split(' ').map(str::to_owned).collect();
                &line[..nul]
            }
            Some(_) => return Err(PktLineError::Malformed),
            None => line,
        };
        updates.push(parse_update(line)?);
        offset += length;
    }
}

fn incomplete(needed: usize) -> Result<Option<Commands>, PktLineError> {
    if needed > MAX_COMMANDS_BYTES {
        Err(PktLineError::TooLong)
    } else {
        Ok(None)
    }
}

fn parse_update(line: &[u8]) -> Result<RefUpdate, PktLineError> {
    let line = std::str::from_utf8(line).map_err(|_| PktLineError::Malformed)?;
    if line.starts_with("shallow ") || line.starts_with("push-cert") {
        return Err(PktLineError::Unsupported);
    }
    let mut fields = line.splitn(3, ' ');
    let (Some(old), Some(new), Some(name)) = (fields.next(), fields.next(), fields.next()) else {
        return Err(PktLineError::Malformed);
    };
    let is_sha = |value: &str| {
        matches!(value.len(), 40 | 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
    };
    if !is_sha(old) || !is_sha(new) || name.is_empty() {
        return Err(PktLineError::Malformed);
    }
    Ok(RefUpdate {
        old: old.to_owned(),
        new: new.to_owned(),
        name: name.to_owned(),
    })
}

/// The answer to a push refused before Git ran: Git shows `reason` next to the
/// ref, as `[remote rejected]`. With `side-band-64k`, the report travels on
/// band 1 and `reason` is also printed as a `remote:` message.
pub(crate) fn refusal_report(commands: &Commands, reason: &str) -> Vec<u8> {
    let reason = reason.replace(['\n', '\r'], " ");
    let mut report = encode(b"unpack ok\n");
    for update in &commands.updates {
        report.extend(encode(format!("ng {} {reason}\n", update.name).as_bytes()));
    }
    report.extend_from_slice(FLUSH);
    if !commands.has_capability("side-band-64k") && !commands.has_capability("side-band") {
        return report;
    }
    let mut answer = Vec::new();
    let mut message = vec![2];
    message.extend(format!("magentos: {reason}\n").as_bytes());
    answer.extend(encode(&message));
    for chunk in report.chunks(999 - 5) {
        let mut data = vec![1];
        data.extend_from_slice(chunk);
        answer.extend(encode(&data));
    }
    answer.extend_from_slice(FLUSH);
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = "0000000000000000000000000000000000000000";
    const NEW: &str = "1111111111111111111111111111111111111111";

    fn command(line: &str) -> Vec<u8> {
        encode(line.as_bytes())
    }

    #[test]
    fn a_push_head_gives_its_updates_and_capabilities() {
        let mut body = command(&format!(
            "{OLD} {NEW} refs/heads/magentos/x\0report-status side-band-64k agent=git/2\n"
        ));
        body.extend(command(&format!("{NEW} {OLD} refs/heads/other\n")));
        body.extend_from_slice(FLUSH);
        let length = body.len();
        body.extend_from_slice(b"PACK....");

        let commands = parse_commands(&body).unwrap().unwrap();

        assert_eq!(commands.length, length);
        assert_eq!(
            commands.updates,
            [
                RefUpdate {
                    old: OLD.to_owned(),
                    new: NEW.to_owned(),
                    name: "refs/heads/magentos/x".to_owned(),
                },
                RefUpdate {
                    old: NEW.to_owned(),
                    new: OLD.to_owned(),
                    name: "refs/heads/other".to_owned(),
                },
            ]
        );
        assert!(commands.has_capability("report-status"));
        assert!(commands.has_capability("side-band-64k"));
    }

    #[test]
    fn a_partial_head_asks_for_more() {
        let mut body = command(&format!("{OLD} {NEW} refs/heads/x\0report-status\n"));
        body.extend_from_slice(FLUSH);

        for end in [0, 3, 10, body.len() - 1] {
            assert_eq!(parse_commands(&body[..end]), Ok(None), "{end}");
        }
    }

    #[test]
    fn malformed_heads_are_refused() {
        for body in [
            b"zzzz".to_vec(),
            b"0003".to_vec(),
            command("not a command\n"),
            command(&format!("{OLD} short refs/heads/x\n")),
            command(&format!("{OLD} {NEW} \n")),
        ] {
            assert_eq!(parse_commands(&body), Err(PktLineError::Malformed));
        }
        assert_eq!(
            parse_commands(&command(&format!("shallow {NEW}\n"))),
            Err(PktLineError::Unsupported)
        );
    }

    #[test]
    fn a_head_that_never_ends_is_refused() {
        let line = command(&format!("{OLD} {NEW} refs/heads/{}\n", "x".repeat(900)));
        let body: Vec<u8> = line
            .iter()
            .copied()
            .cycle()
            .take(MAX_COMMANDS_BYTES + 1000)
            .collect();

        assert_eq!(parse_commands(&body), Err(PktLineError::TooLong));
    }

    #[test]
    fn a_refusal_names_each_ref_with_the_reason() {
        let mut head = command(&format!("{OLD} {NEW} refs/heads/main\0report-status\n"));
        head.extend_from_slice(FLUSH);
        let commands = parse_commands(&head).unwrap().unwrap();

        let report = refusal_report(&commands, "not your\nbranch");

        assert_eq!(
            report,
            [
                encode(b"unpack ok\n"),
                encode(b"ng refs/heads/main not your branch\n"),
                FLUSH.to_vec(),
            ]
            .concat()
        );
    }

    #[test]
    fn a_refusal_travels_on_the_side_band_when_asked() {
        let mut head = command(&format!(
            "{OLD} {NEW} refs/heads/main\0report-status side-band-64k\n"
        ));
        head.extend_from_slice(FLUSH);
        let commands = parse_commands(&head).unwrap().unwrap();

        let report = refusal_report(&commands, "no");

        let message = encode(b"\x02magentos: no\n");
        assert!(report.starts_with(&message));
        assert_eq!(report[message.len() + 4], 1, "band 1 carries the report");
        assert!(report.ends_with(FLUSH));
    }
}
