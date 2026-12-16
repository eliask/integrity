use super::{Check, Finding, Stage, Status};
use text_policy::{Class, Edition};

pub(super) const RULES_VERSION: u32 = 1;

const C0: [&str; 32] = [
    "nul", "soh", "stx", "etx", "eot", "enq", "ack", "bel", "bs", "tab", "lf", "vt", "ff", "cr",
    "so", "si", "dle", "dc1", "dc2", "dc3", "dc4", "nak", "syn", "etb", "can", "em", "sub", "esc",
    "fs", "gs", "rs", "us",
];

pub(super) fn check(edition: Edition, bytes: &[u8], cap: usize) -> Check {
    let mut check = Check::new(cap);
    let mut base = 0;
    for chunk in bytes.utf8_chunks() {
        for (i, c) in chunk.valid().char_indices() {
            let at = base + i;
            if let Some((rule, message)) = effect(edition, c, bytes.get(at..).unwrap_or_default()) {
                let status = if check.status == Status::Invalid {
                    Status::Invalid
                } else {
                    Status::Attention
                };
                check.push(
                    Finding::new(rule, Stage::Terminal, Some(at..at + c.len_utf8()), message),
                    status,
                );
            }
        }
        let start = base + chunk.valid().len();
        for (i, &b) in chunk.invalid().iter().enumerate() {
            if b == 0x9B {
                check.push(Finding::new("raw_csi_byte", Stage::Terminal, Some(start + i..start + i + 1),
                    "A parser in 8-bit terminal control mode can treat byte 9B as CSI (control sequence introducer)."), check.status);
            }
        }
        if !chunk.invalid().is_empty() {
            check.push(
                Finding::new(
                    "malformed_utf8",
                    Stage::Terminal,
                    Some(start..start + chunk.invalid().len()),
                    "These bytes are malformed UTF-8.",
                ),
                Status::Invalid,
            );
        }
        base = start + chunk.invalid().len();
    }
    check
}

fn effect(edition: Edition, c: char, tail: &[u8]) -> Option<(&'static str, String)> {
    if let Some((setting, signal, action)) = match c {
        '\x03' => Some(("VINTR", "SIGINT", "interrupts the reader by default")),
        '\x1c' => Some(("VQUIT", "SIGQUIT", "terminates the reader by default")),
        '\x1a' => Some(("VSUSP", "SIGTSTP", "suspends the reader by default")),
        _ => None,
    } {
        let rule = *C0.get(c as usize)?;
        return Some((
            rule,
            format!(
                "If the byte reaches a tty with its usual {setting} assignment and ISIG enabled, the tty sends {signal} to the foreground process group. This {action}. Unless NOFLSH is set, the tty can flush queued input, including an unread opening paste marker. Later lines can reach the shell after the reader exits or stops."
            ),
        ));
    }
    let message = match c {
        '\0' => "An input layer or application may drop NUL if it receives it. Sender filtering and the reader's input handling determine whether it survives.",
        '\x04' => "If this is the tty's EOF character in canonical (line-buffered) mode, it delivers pending input or signals EOF on an empty line.",
        '\x07' => "If a receiving application emits BEL and the output terminal has its bell enabled, it can ring. An input binding may consume it first.",
        '\x08' | '\x7f' => "A line editor or line-buffered tty can erase the previous character if this byte is bound or assigned to erase.",
        '\t' => "A receiving editor may insert indentation or invoke completion, depending on its bindings and whether it recognizes the paste.",
        '\n' => "A receiving editor may submit the line at an unbracketed prompt or insert editable text if it recognizes the paste.",
        '\r' => "The tty can map CR to LF if ICRNL is set. A receiving editor may submit the line at an unbracketed prompt or insert editable text in a recognized paste.",
        '\x11' => "If software flow control (IXON) is enabled and Ctrl-Q is the start character, the tty can resume output.",
        '\x13' => "If software flow control (IXON) is enabled and Ctrl-S is the stop character, the tty can suspend output.",
        '\x15' => "A line-buffered tty or editor may erase the input line if Ctrl-U is assigned or bound to that action.",
        '\x17' => "A line-buffered tty or editor may erase a word if Ctrl-W is assigned or bound to that action.",
        '\x1b' if tail.starts_with(b"\x1b[201~") => "This ESC starts a bracketed-paste end marker. If it reaches an editor collecting a paste, the editor may end collection early. A terminal output parser may interpret the sequence if an application emits it.",
        '\x1b' => "If ESC reaches a receiving editor, it may start a key sequence or paste delimiter. An embedded paste end marker can end collection early. An output terminal may interpret an ESC sequence if an application emits it.",
        '\0'..='\x1f' => "If this control reaches a receiving application, the application may consume it as a key binding or retain it as data, depending on its input mode.",
        '\u{0080}'..='\u{009f}' => return Some(("c1_control", "Some senders filter C1 controls. A receiving application may keep this decoded Unicode scalar as text. A parser in an 8-bit control mode may interpret individual bytes differently.".into())),
        _ if edition.classes(c).contains(Class::BidiControl) => return Some(("bidi_control", "A renderer with bidirectional text enabled can display adjacent text in a different order. The escaped source shows the order of the input.".into())),
        _ => return None,
    };
    Some((
        if c == '\x7f' {
            "del"
        } else {
            *C0.get(c as usize)?
        },
        message.into(),
    ))
}
