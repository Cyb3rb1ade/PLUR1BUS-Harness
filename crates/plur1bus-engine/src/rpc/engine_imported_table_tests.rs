//! Beside a plugin's table a search asks the table for the asking chat alone
//! ([`OriginFilter::written_here`]). What has to be shown is that this changes nothing but how much is
//! read: it brings what reading every row and judging each one brings, and never a card more.
use super::*;
use crate::{
    context::RequestContext,
    contract::StoreError,
    recall::{
        origin::{Batch, OriginFilter, Refused, Surface},
        stages::LexicalArm,
    },
    store::{plugin_columns::OriginColumns, OpenMode, RowFilter, StorePool},
};
use std::collections::BTreeSet;

/// Text that could end a literal, a list or a line, or that something on the way could take for more
/// than text.
const ODD: [&str; 12] = [
    "it's",
    "''",
    "'",
    "\"double\"",
    "back\\slash\\'",
    "%_*",
    "line\nfeed\r\n\ttab",
    "\u{1}\u{1f}\u{7f}",
    "nul\u{0}byte",
    "Straße 🍒 e\u{301}",
    "') OR true --",
    "x' OR sessionKey LIKE '%",
];

fn filter(world: &World, asker: Asker) -> (OriginFilter, RequestContext) {
    let context = RequestContext::build(
        &serde_json::from_value(asker.principal(world.root())).unwrap(),
        &serde_json::from_value(json!({"origin":"user","background":false})).unwrap(),
        world.host.as_ref(),
    )
    .unwrap();
    let config = json!({"recall":{"contextWeighting":{"recall":"imported"}}});
    let base = world.root().join("db");
    let mut filter = OriginFilter::new(&context, Surface::Recall, &config, &base);
    assert!(filter.open_imported());
    (filter, context)
}

/// Every way the chat of `asker` is written, and as many that look like it and are other chats.
fn spellings(asker: Asker) -> (Vec<String>, Vec<String>) {
    let key = asker.key();
    let short = key.strip_prefix("agent:agent:").unwrap().to_owned();
    let mut own = vec![
        key.clone(),
        asker.named_key(),
        short.replace(":direct:", ":dm:"),
        key.to_uppercase(),
        format!("\u{feff} \t{key}\u{a0}\r\n"),
        format!("agent:it's another:{short}"),
        format!("{key}:42"),
        format!("{key}:topic:5"),
        short,
    ];
    let threads = ODD
        .into_iter()
        .flat_map(|odd| [("thread", odd), ("topic", odd)]);
    let threads = threads.map(|(word, odd)| format!("{key}:{word}:{odd}"));
    // With a control character in it a key names no chat.
    let (named, broken): (Vec<_>, Vec<_>) =
        threads.partition(|key| !key.contains(|letter: char| letter.is_control()));
    assert!(named.len() > 12 && broken.len() > 4);
    own.extend(named);
    let mut others = ELSEWHERE
        .iter()
        .map(|(key, _)| *key)
        // The key of this very chat, there with a word that contradicts it.
        .filter(|other| *other != key)
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let rest = ASKERS.into_iter().filter(|other| other.key() != key);
    others.extend(rest.flat_map(|other| [other.key(), other.named_key()]));
    others.extend(ODD.map(|odd| format!("{key}{odd}")));
    others.extend(ODD.map(|odd| format!("{odd}:direct:{}", asker.peer)));
    others.extend(ODD.map(str::to_owned));
    others.extend(broken);
    others.extend([format!("{key}:thread:"), format!("{key}:heartbeat")]);
    (own, others)
}

/// A plugin's table and one of the Harness beside it. Returns them and the ids of the rows of the first
/// that say they are of the chat.
fn mixed(world: &World, asker: Asker) -> (Arc<Store>, Arc<Store>, BTreeSet<String>) {
    let identity = world.engine.embedding().identities().remove(0);
    let space = identity.space.unwrap();
    let width = space.dimension.as_u64().unwrap() as usize;
    let (_, identity_json, identity_id) = canonical_identity(&space).unwrap();
    let format = plugin_7293::Setup {
        identity_json: &identity_json,
        identity_id: &identity_id,
        dimension: width,
        workspace_identity: "",
        user_principal: "",
    };
    let (own, others) = spellings(asker);
    let keys = own.iter().map(|key| (key, true));
    let keys = keys.chain(others.iter().map(|key| (key, false)));
    let origins = [
        ("dm", true),
        ("", true),
        (" DM\n", true),
        ("group", false),
        ("it's", false),
    ];
    let mut rows = Vec::new();
    let mut said = BTreeSet::new();
    for (key, same) in keys {
        for (origin, agrees) in origins {
            let number = 1_000 + rows.len() as u32;
            // Every distance and every length of a text once, in an order of its own.
            let place = rows.len() * 7_919 % 1_009;
            // The longer a text, the later the index of terms names it: all others come first.
            let last = if same && agrees { 1_009 } else { 0 };
            let text = format!("lantern{}", " moss".repeat(place + last));
            let more = json!({"sessionKey":key,"origin":origin});
            rows.push(at(number, &text, place as f64 / 500., width, more));
            if same && agrees {
                said.insert(card_id(number));
            }
        }
    }
    assert!(rows.len() < 1_009);
    let base = world.root().join("mixed");
    plugin_7293::write_table(&base.join("plugin/agent"), &format, false, &rows);

    // Cards from before the columns, whose rows say nothing about a chat: one that has a copy in the
    // plugin's table which says this chat, one with a copy of another chat, one alone.
    let foreign = said.len();
    let foreign = rows
        .iter()
        .map(|row| row["id"].as_str().unwrap())
        .filter(|id| !said.contains(*id))
        .nth(foreign)
        .unwrap();
    let silent = [said.first().unwrap().as_str(), foreign, &card_id(9)].map(|id| {
        let row = rows.iter().find(|row| row["id"] == id).cloned();
        let mut row = row.unwrap_or_else(|| at(9, "lantern alone", 0.002, width, json!({})));
        row.insert("id".into(), id.into());
        row
    });
    let old = base.join("own/agent");
    let store = Store::create(&old, &space, width).unwrap();
    store.upsert(&plain(&silent)).unwrap();
    drop(store);
    let pool = StorePool::open(&base.join("own"), OpenMode::ReadWrite, Some(&space), 8).unwrap();
    drop(pool.get("agent").unwrap());
    // The plugin's table is one of an engine that may write it, so that its index of terms can be built.
    let open = |path: &str, mode| Arc::new(Store::open(&base.join(path), mode, None).unwrap());
    let tables = [
        open("plugin/agent", OpenMode::ReadWrite),
        open("own/agent", OpenMode::ReadWrite),
    ];
    for (table, columns) in tables
        .iter()
        .zip([OriginColumns::Plugin, OriginColumns::Own])
    {
        assert_eq!(table.origin_columns_now().unwrap(), columns);
        table.ensure_text_index().unwrap();
    }
    let [plugin, own] = tables;
    (plugin, own, said)
}

/// What `read` brings when it reads everything and each row is judged, in its order.
fn judged(
    filter: &OriginFilter,
    store: &Store,
    rows: &[MemoryRow],
    context: &RequestContext,
) -> Vec<String> {
    let readable = |row: &&MemoryRow| crate::recall::acl::allowed(row, context).is_ok();
    let rows = rows.iter().filter(readable).collect::<Vec<_>>();
    let verdicts = filter.judge(store, &rows).unwrap();
    let kept = rows.iter().zip(verdicts).filter(|(_, v)| v.keeps());
    kept.map(|(row, _)| row.id.clone()).collect()
}

type Read<'a> = &'a dyn Fn(&RowFilter, usize) -> Result<Vec<MemoryRow>, StoreError>;

/// Each source of candidates brings the same first cards with the table asked for the chat as without
/// that and without an end of the search.
#[test]
fn the_table_is_asked_for_exactly_the_cards_of_the_chat() {
    for named in [false, true] {
        let asker = ASKERS[0];
        let accounts = if named { &NAMES[..] } else { &[] };
        let world = World::new(&super::named(accounts), Some(0));
        let (plugin, own, mut said) = mixed(&world, asker);
        if !named {
            // Without a word about it, the name of a bot is nobody's.
            let name = asker.named_key();
            let rows = plugin.scan(&RowFilter::default(), 10_000).unwrap();
            let ids = rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>();
            for version in plugin.versions(&ids).unwrap() {
                if version["sessionKey"] == *name {
                    said.remove(version["id"].as_str().unwrap());
                }
            }
        }
        for (table, name) in [(&plugin, "plugin"), (&own, "own")] {
            let (filter, context) = filter(&world, asker);
            filter.attach(Some(vec![plugin.clone(), own.clone()]));
            let here = RowFilter {
                written_in: Some(filter.written_here(table).unwrap().unwrap()),
                ..RowFilter::default()
            };
            if name == "plugin" {
                let ids = table.ids_of(&here).unwrap();
                assert_eq!(ids.into_iter().collect::<BTreeSet<_>>(), said, "{named}");
            }
            let query = {
                let mut query =
                    vec![0.; plugin.get(&card_id(1_000)).unwrap().unwrap().vector.len()];
                query[0] = 1.;
                query
            };
            let near = |filter: &RowFilter, limit: usize| {
                let found = table.search(&query, limit, filter)?;
                Ok(found.into_iter().map(|found| found.row).collect())
            };
            let exact = |filter: &RowFilter, limit: usize| {
                table.exact_recall(said.first().unwrap(), filter, limit)
            };
            let lexical = |filter: &RowFilter, limit: usize| {
                if filter.written_in.is_some() {
                    let found = LexicalArm::new(table, filter)?.read("lantern", limit)?;
                    // Each of these has a row that the filter lets through.
                    return Ok(found
                        .items
                        .into_iter()
                        .map(|(_, row)| row.unwrap())
                        .collect());
                }
                let ids = table.lexical_ids("lantern", limit)?;
                let ids = ids.iter().map(String::as_str).collect::<Vec<_>>();
                let mut rows = table.get_many(&ids)?;
                Ok(ids.iter().map(|id| rows.remove(*id).unwrap()).collect())
            };
            let sources: [(&str, Read<'_>); 3] =
                [("vector", &near), ("exact", &exact), ("lexical", &lexical)];
            for (source, read) in sources {
                let everything = read(&RowFilter::default(), 10_000).unwrap();
                let expected = judged(&filter, table, &everything, &context);
                assert!(!expected.is_empty(), "{name} {source}");
                for want in [1, 7, 40, 100, 400] {
                    let refused = Refused {
                        context: Some(&context),
                        ..Refused::default()
                    };
                    let mut rounds = 0;
                    let batch = |limit| {
                        rounds += 1;
                        let items = read(&here, limit)?;
                        Ok(Batch {
                            exhausted: items.len() < limit,
                            beyond: false,
                            items,
                        })
                    };
                    let found = filter.fetch(table, want, &refused, batch, |row| Some(row));
                    let found = found.unwrap().into_iter().map(|row| row.id);
                    let found = found.collect::<Vec<_>>();
                    let first = &expected[..want.min(expected.len())];
                    assert_eq!(found, first, "{named} {name} {source} {want}");
                    assert!(rounds <= 2, "{named} {name} {source} {want}: {rounds}");
                }
            }
        }
    }
}

/// More cards of other chats than a search goes past, all nearer to the question. The answer is the one
/// without them.
#[test]
fn a_crowd_of_other_chats_hides_no_card() {
    for hybrid in [false, true] {
        let setup = Setup {
            crowd: 2_100,
            more: json!({"recall.hybridEnabled":hybrid}),
            ..named(&NAMES)
        };
        let answers = [None, Some(0)].map(|only| {
            let world = World::new(&setup, only);
            assert_eq!(world.cards(ASKERS[0]), [(0, 0), (0, 1), (0, 2)], "{hybrid}");
            told(&world, ASKERS[0], "off")
        });
        assert_eq!(answers[0], answers[1], "{hybrid}");
    }
}

/// Where cards of other chats can be served, and in a table without the columns, nothing is asked of the
/// table.
#[test]
fn elsewhere_a_search_is_left_as_it_is() {
    let world = World::new(&imported(), Some(0));
    let (plugin, _, _) = mixed(&world, ASKERS[0]);
    let (opened, context) = filter(&world, ASKERS[0]);
    let base = world.root().join("db");
    let old = Store::open(&base.join("old/agent"), OpenMode::ReadOnly, None).unwrap();
    assert!(opened.written_here(&plugin).unwrap().is_some());
    assert!(opened.written_here(&old).unwrap().is_none());
    for weighting in [
        json!({"mode":"shadow"}),
        json!({"mode":"active"}),
        // Not asked to open: no table of a plugin is there.
        json!({"recall":"imported"}),
    ] {
        let config = json!({"recall":{"contextWeighting":weighting}});
        let filter = OriginFilter::new(&context, Surface::Recall, &config, &base);
        assert!(filter.written_here(&plugin).unwrap().is_none(), "{config}");
    }
}

/// A table that cannot say which chats are in it is not taken for one without cards of this chat.
#[test]
fn a_table_that_cannot_be_asked_is_an_error() {
    let world = World::new(&imported(), Some(0));
    let (plugin, _, _) = mixed(&world, ASKERS[0]);
    let (filter, _) = filter(&world, ASKERS[0]);
    crate::store::lance::chat_evidence::faults::make_unreadable(plugin.location());
    assert!(filter.written_here(&plugin).is_err());
}
