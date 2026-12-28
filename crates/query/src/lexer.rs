use crate::Diagnostic;

const MAX_BYTES: usize = 4096;
const MAX_TOKENS: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Word,
    Quoted,
    Symbol,
    End,
}

pub(crate) struct Token {
    pub kind: Kind,
    pub text: String,
    start: usize,
    end: usize,
}

impl Token {
    pub fn is(&self, s: &str) -> bool {
        self.kind != Kind::Quoted && self.text.eq_ignore_ascii_case(s)
    }

    pub fn error(&self, message: impl Into<String>) -> Diagnostic {
        Diagnostic::new(self.start, self.end, message)
    }
}

fn word_char(ch: char) -> bool {
    ch.is_alphanumeric() || "_-.:+".contains(ch)
}

pub(crate) fn lex(input: &str) -> Result<Vec<Token>, Diagnostic> {
    if input.len() > MAX_BYTES {
        return Err(Diagnostic::new(
            0,
            input.len(),
            "DQL exceeds 4096 UTF-8 bytes",
        ));
    }
    if let Some(pos) = input.find('\0') {
        return Err(Diagnostic::new(pos, pos + 1, "Unexpected null character"));
    }
    let mut tokens = Vec::new();
    let mut chars = input.char_indices().peekable();
    while let Some((start, first)) = chars.next() {
        if first.is_whitespace() {
            continue;
        }
        if tokens.len() == MAX_TOKENS {
            return Err(Diagnostic::new(
                start,
                input.len(),
                "DQL exceeds 256 tokens",
            ));
        }
        let mut text = String::new();
        let kind = match first {
            '\'' | '"' => {
                loop {
                    match chars.next() {
                        Some((_, ch)) if ch == first => break,
                        Some((p, '\\')) => match chars.next() {
                            Some((_, ch @ ('"' | '\'' | '\\'))) => text.push(ch),
                            Some((q, ch)) => {
                                return Err(Diagnostic::new(
                                    p,
                                    q + ch.len_utf8(),
                                    "Only quotes and backslashes can be escaped",
                                ))
                            }
                            None => {
                                return Err(Diagnostic::new(p, input.len(), "Incomplete escape"))
                            }
                        },
                        Some((_, ch)) => text.push(ch),
                        None => {
                            return Err(Diagnostic::new(
                                start,
                                input.len(),
                                "Unterminated quoted value",
                            ))
                        }
                    }
                }
                Kind::Quoted
            }
            '(' | ')' | ',' | '=' | '~' | '!' | '<' | '>' => {
                text.push(first);
                if let Some((_, ch)) = chars
                    .next_if(|&(_, ch)| matches!((first, ch), ('!' | '<' | '>', '=') | ('!', '~')))
                {
                    text.push(ch);
                }
                Kind::Symbol
            }
            ch if word_char(ch) => {
                text.push(ch);
                while let Some((_, x)) = chars.next_if(|&(_, x)| word_char(x)) {
                    text.push(x);
                }
                Kind::Word
            }
            _ => {
                return Err(Diagnostic::new(
                    start,
                    start + first.len_utf8(),
                    "Unexpected character. Quote values containing special characters",
                ))
            }
        };
        let end = chars.peek().map_or(input.len(), |&(pos, _)| pos);
        tokens.push(Token {
            kind,
            text,
            start,
            end,
        });
    }
    tokens.push(Token {
        kind: Kind::End,
        text: String::new(),
        start: input.len(),
        end: input.len(),
    });
    Ok(tokens)
}
