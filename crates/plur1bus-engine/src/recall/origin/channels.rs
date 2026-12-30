//! What the ids of each channel say about the chat (RS2-12a).
//!
//! A channel adapter of the Harness and a host of the plugin write one chat in different ways: with the
//! thread of a message behind the chat id, as `channel` or as `group`, with a prefix. The stored key keeps
//! what was written; these rules say which keys name one chat, so cards from before the rules are read by
//! them too. Each rule is a fixed pattern of one channel. What does not match it exactly stays as it is
//! and names a chat of its own: that keeps a card back, the other way round would show it elsewhere.
//!
//! All ids are trimmed and lower-cased before they get here.

use super::chat::ChatKind;
use std::borrow::Cow;

/// What the host of the plugin writes behind the key of a chat for a run that nobody asked for.
const HEARTBEAT: &str = "heartbeat";

/// Ids with colons that the host of the plugin writes: the channel, whether the chat is a direct one, and
/// the form, in which `*` is one part.
const WITH_COLONS: [(&str, bool, &str); 16] = [
    ("buzz", false, "buzz:*"),
    ("clickclack", true, "dm:*"),
    ("clickclack", false, "channel:*"),
    ("clickclack", false, "group:*"),
    ("clickclack", false, "thread:*"),
    ("feishu", true, "comment-doc:*:*"),
    ("feishu", false, "*:sender:*"),
    ("feishu", false, "*:topic:*:sender:*"),
    ("qa-channel", true, "dm:*"),
    ("qa-channel", false, "channel:*"),
    ("qa-channel", false, "group:*"),
    ("qa-channel", false, "thread:*"),
    ("signal", true, "uuid:*"),
    ("slack", true, "team:*:user:*"),
    ("slack", false, "team:*:channel:*"),
    ("tlon", false, "club:*"),
];

/// Whether `peer` has colons and is an id that the adapter of the Harness or the host of the plugin writes
/// for such a chat. In every other id a colon means that something else follows, and nobody knows what.
pub(super) fn has_own_colons(provider: &str, kind: ChatKind, peer: &str) -> bool {
    let direct = kind == ChatKind::Direct;
    let parts = peer.split(':').collect::<Vec<_>>();
    if parts.len() < 2 {
        return false;
    }
    let is = |form: &str| {
        let words = form.split(':').collect::<Vec<_>>();
        words.len() == parts.len()
            && words
                .iter()
                .zip(&parts)
                .all(|(word, part)| word == part || (*word == "*" && !part.is_empty()))
    };
    WITH_COLONS
        .iter()
        .any(|&(channel, of_direct, form)| channel == provider && of_direct == direct && is(form))
        || match (provider, parts.as_slice()) {
            // The chat with a thread behind it, as the adapter of the Harness writes it. A direct chat has
            // the id of a person, which is not negative.
            ("telegram", _) => {
                chat_of(provider, peer) != peer && !(direct && peer.starts_with('-'))
            }
            ("slack", _) => chat_of(provider, peer) != peer,
            // A person at a terminal of the Harness, whose id is not from a channel.
            ("cli", ["cli", person @ ..]) => direct && !person.contains(&""),
            // The adapter of the Harness names the room of a direct chat, the host the person.
            ("matrix", _) => {
                let sigils = if direct { ['!', '@'] } else { ['!', '#'] };
                let chat = chat_of(provider, peer);
                chat.strip_prefix(sigils).is_some_and(matrix_id)
            }
            ("msteams", [number, id]) => {
                let id = match id.rsplit_once("@thread.") {
                    Some((id, version)) if !direct => {
                        let known = |byte: u8| byte.is_ascii_alphanumeric();
                        (!version.is_empty() && version.bytes().all(known)).then_some(id)
                    }
                    _ => (direct && !id.contains('@')).then_some(*id),
                };
                digits(number, 1, 20) && id.is_some_and(|id| !id.is_empty())
            }
            // An account `direct` before a plain peer is no peer `direct:<name>`.
            ("a2a", [peer, context]) => {
                direct
                    && ![*peer, *context].contains(&"")
                    && !matches!(*peer, "direct" | "dm")
                    && *context != HEARTBEAT
            }
            _ => false,
        }
}

/// Whether the id can only be that of a group, which nobody has a direct chat with.
pub(super) fn is_group_id(provider: &str, id: &str) -> bool {
    let number = id.strip_prefix('-').unwrap_or_default();
    provider == "telegram" && !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
}

/// The chat that `peer` is or lies in: the id without the thread or topic of a message, which everybody in
/// the chat can read.
///
/// A Discord thread has an id of its own and may be private, so it is a chat of its own.
pub(super) fn chat_of<'a>(provider: &str, peer: &'a str) -> &'a str {
    let chat = match provider {
        // `<chat>:<message_thread_id>`. Telegram counts replies in a group without topics as threads too.
        "telegram" => peer.split_once(':').and_then(|(chat, thread)| {
            let id = chat.strip_prefix('-').unwrap_or(chat);
            (digits(id, 1, 20) && digits(thread, 1, 20)).then_some(chat)
        }),
        // `<conversation>:<ts>`.
        "slack" => peer.split_once(':').and_then(|(chat, thread)| {
            let (seconds, fraction) = thread.split_once('.')?;
            let stamped = digits(seconds, 1, 10) && digits(fraction, 1, 6);
            (slack_id(chat, "cdgw") && stamped).then_some(chat)
        }),
        // `<room>:$<event>`. A room id has colons of its own, but no server name begins with `$`.
        "matrix" => peer
            .rsplit_once(":$")
            .filter(|(room, event)| {
                room.strip_prefix('!').is_some_and(matrix_id) && matrix_id(event)
            })
            .map(|(room, _)| room),
        // The host marks a peer without a phone number.
        "signal" => peer.strip_prefix("uuid:").filter(|id| uuid(id)),
        _ => None,
    };
    chat.unwrap_or(peer)
}

/// Whether `channel` and `group` are one chat for this id, because the channel never gives it twice. `chat`
/// is the id without its thread, and it has to be an id of the form the channel gives.
///
/// - Discord: its ids are "guaranteed to be unique across all of Discord", except for a child object
///   that shares the id of its parent (<https://docs.discord.com/developers/reference>).
/// - Matrix: a room id is a unique identifier whose server part is the server that gave it
///   (<https://spec.matrix.org/v1.8/appendices/#identifier-grammar>).
///
/// Slack documents neither for its conversation ids, so there the two stay apart.
pub(super) fn one_id_one_chat(provider: &str, chat: &str) -> bool {
    match provider {
        "discord" => digits(chat, 1, 20),
        "matrix" => chat.strip_prefix('!').is_some_and(matrix_id),
        _ => false,
    }
}

/// The account of a direct chat as its key holds it. `None` where the key could not be read back.
///
/// A Matrix account is a whole user id, `@bot:server:8448`. Its colons are written as `%3a`, and a `%` as
/// `%25`, so no two accounts are written alike. Every such id has a colon, so no key from before this rule
/// holds one. All other accounts are written as they are.
pub(super) fn written_account<'a>(provider: &str, account: &'a str) -> Option<Cow<'a, str>> {
    if provider == "matrix" && account.contains(['%', ':']) {
        let written = account.replace('%', "%25").replace(':', "%3a");
        return Some(Cow::Owned(written));
    }
    (!account.is_empty() && !account.contains(':')).then_some(Cow::Borrowed(account))
}

/// Whether the account in a key is a name somebody gave it, as the host of the plugin writes, and not the
/// id under which the adapter of the Harness knows its bot. No request of the Harness is asked from such a
/// chat. Only for channels whose ids have a form of their own.
pub(super) fn is_account_name(provider: &str, account: &str) -> bool {
    let id = match provider {
        "telegram" | "discord" => digits(account, 1, 20),
        "slack" => slack_id(account, "uw") && account.contains(|c: char| c.is_ascii_digit()),
        "signal" => account
            .strip_prefix('+')
            .is_some_and(|number| digits(number, 1, 15)),
        "matrix" => account.starts_with('@') && account.contains("%3a"),
        _ => return false,
    };
    !id
}

/// Whether `peer` is the id the channel gave a person, the same for every bot, and not a name from the
/// `identityLinks` of the host.
pub(super) fn is_user(provider: &str, peer: &str) -> bool {
    provider == "telegram" && digits(peer, 1, 20)
}

/// Whether the id of a direct chat is the one its channel gives the person it is with, as the adapter of the
/// Harness writes it. A name, a placeholder and the id of a group or of another channel are none.
pub(super) fn names_person(provider: &str, peer: &str) -> bool {
    let number = |text: &str, most| digits(text, 1, most) && !text.starts_with('0');
    match provider {
        "telegram" => number(peer, 20),
        "signal" => {
            uuid(peer)
                || peer
                    .strip_prefix('+')
                    .is_some_and(|phone| number(phone, 15))
        }
        // The key a person signs with.
        "buzz" => peer.len() == 64 && peer.bytes().all(|byte| byte.is_ascii_hexdigit()),
        // Discord and Slack name the conversation, Matrix the room, e-mail the thread.
        _ => false,
    }
}

fn digits(text: &str, least: usize, most: usize) -> bool {
    (least..=most).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn slack_id(text: &str, kinds: &str) -> bool {
    let mut letters = text.chars();
    letters.next().is_some_and(|kind| kinds.contains(kind))
        && (3..=32).contains(&text.len())
        && letters.all(|letter| letter.is_ascii_lowercase() || letter.is_ascii_digit())
}

/// The id of a room or an event without its sigil: in newer rooms the id alone, in older ones also the
/// server that gave it, with its port.
fn matrix_id(text: &str) -> bool {
    let (id, server) = text
        .split_once(':')
        .map_or((text, None), |(id, server)| (id, Some(server)));
    plain(id) && server.is_none_or(server_name)
}

/// A host name, an IPv4 address or an IPv6 address in brackets, and a port or none.
fn server_name(text: &str) -> bool {
    let (host, rest) = if text.starts_with('[') {
        let end = text.find(']').map_or(0, |end| end + 1);
        text.split_at(end)
    } else {
        text.split_at(text.find(':').unwrap_or(text.len()))
    };
    let address = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'));
    let named = address.map_or_else(
        || {
            let letter = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-');
            !host.is_empty() && host.bytes().all(letter)
        },
        |address| address.parse::<std::net::Ipv6Addr>().is_ok(),
    );
    let port = rest.strip_prefix(':').map(|port| digits(port, 1, 5));
    // The host writes a run of its own behind the id of a room, where a server would stand.
    let run = [HEARTBEAT, "active-memory"].contains(&host);
    named && !run && port.unwrap_or(rest.is_empty())
}

/// Something without a space or a colon in it.
fn plain(text: &str) -> bool {
    !text.is_empty() && !text.contains(|c: char| c == ':' || c.is_whitespace())
}

fn uuid(text: &str) -> bool {
    text.len() == 36 && uuid::Uuid::try_parse(text).is_ok()
}
