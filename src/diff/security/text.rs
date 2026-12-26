//! A security change in words, for Markdown and the CI formats. Every list and
//! text is cut, and starts with what the other side does not have.

use std::cell::Cell;

use super::details::work;
use super::requirement::EffectiveRequirement;
use super::scheme::{Definition, DefinitionChange, FieldDifference};
use super::{Notes, SecurityChange};
use crate::models::SecurityRequirement;
use crate::utils::cut;

/// Most entries shown of one list.
const MAX_ITEMS: usize = 10;

/// Longest name, scope or value shown, in characters.
const MAX_CHARS: usize = 100;

/// Characters of names, scopes and values after which the lists of one part of
/// the text stop, each after its first entry at the earliest.
const MAX_PART: usize = 800;

/// The first [`MAX_ITEMS`] entries of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Few<T> {
    pub first: Vec<T>,
    /// How many entries the list has.
    pub total: usize,
}

impl<T> Default for Few<T> {
    fn default() -> Self {
        Few::of(0, [])
    }
}

impl<T> Few<T> {
    pub(super) fn of(total: usize, items: impl IntoIterator<Item = T>) -> Self {
        Few {
            first: items.into_iter().take(MAX_ITEMS).collect(),
            total,
        }
    }
}

/// How many bytes two texts have in common from the start, up to a character
/// boundary.
pub(super) fn shared_start(a: &str, b: &str) -> usize {
    let mut shared = a.bytes().zip(b.bytes()).take_while(|(a, b)| a == b).count();
    while !a.is_char_boundary(shared) {
        shared -= 1;
    }
    shared
}

/// `text`, or when it is too long to show, the parts of it around `places`,
/// where it stops being like others that the reader has to tell it from.
pub(super) fn excerpt(text: &str, places: &[usize]) -> String {
    /// Characters kept before a place.
    const CONTEXT: usize = 20;
    /// Characters shown of each part when there are two.
    const PART: usize = 45;
    if text.char_indices().nth(MAX_CHARS).is_none() {
        return text.to_string();
    }
    let start = |place: usize| {
        let before = text[..place].char_indices().rev();
        before.take(CONTEXT).last().map_or(0, |(start, _)| start)
    };
    let from = |start: usize, chars: usize| {
        let dots = if start > 0 { "…" } else { "" };
        format!("{dots}{}", cut(&text[start..], chars))
    };
    let first = start(places.iter().copied().min().unwrap_or(0));
    let last = start(places.iter().copied().max().unwrap_or(0));
    // The last place is among what is shown from the first one on.
    let together = text[first..last].chars().nth(MAX_CHARS - 2 * CONTEXT);
    if together.is_none() {
        from(first, MAX_CHARS)
    } else {
        let head = from(first, PART);
        let tail = from(last, PART);
        format!("{head}{}", tail.strip_prefix('…').unwrap_or(&tail))
    }
}

/// Writes lists of the spec's texts, marked by `code`, until enough is shown.
struct Lists<'a> {
    code: &'a dyn Fn(&str) -> String,
    left: Cell<usize>,
}

impl Lists<'_> {
    fn text(&self, text: &str) -> String {
        let shown = text.chars().count();
        self.left.set(self.left.get().saturating_sub(shown));
        (self.code)(text)
    }

    /// The first `items`, and how many more of `total` there are.
    fn list<T>(
        &self,
        items: impl IntoIterator<Item = T>,
        total: usize,
        separator: &str,
        show: impl Fn(T) -> String,
    ) -> String {
        let mut out = String::new();
        let mut shown = 0;
        for item in items.into_iter().take(MAX_ITEMS) {
            if shown > 0 {
                if self.left.get() == 0 {
                    break;
                }
                out.push_str(separator);
            }
            out.push_str(&show(item));
            shown += 1;
        }
        if total > shown {
            out.push_str(&format!("{separator}{} more", total - shown));
        }
        out
    }

    fn few<T>(&self, few: &Few<T>, separator: &str, show: impl Fn(&T) -> String) -> String {
        self.list(&few.first, few.total, separator, show)
    }
}

/// `` none → `api_key` or `oauth` (`read`, `write`) ``, then renames, then what
/// changed in the definition of each scheme both sides use. `code` marks a
/// piece of the spec's text.
pub(crate) fn describe_security_change(
    change: &SecurityChange,
    code: &dyn Fn(&str) -> String,
) -> String {
    let (old, new) = (&*change.old, &*change.new);
    let Notes {
        renamed,
        perhaps_renamed,
        redefined,
    } = &change.notes;
    let lists = || Lists {
        code,
        left: Cell::new(MAX_PART),
    };
    let name = |lists: &Lists<'_>, name: &str| {
        lists.text(&excerpt(name, &[old.like_name(name), new.like_name(name)]))
    };
    let mut parts = Vec::new();
    if old != new {
        let before = requirement(old, new, &lists());
        let after = requirement(new, old, &lists());
        let note = if before == after {
            " (they differ in what is left out here)"
        } else {
            ""
        };
        parts.push(format!("{before} → {after}{note}"));
    }
    if renamed.total > 0 {
        let lists = lists();
        let renamed = lists.few(renamed, ", ", |&(from, to)| {
            let (to, from) = (name(&lists, new.name(to)), name(&lists, old.name(from)));
            format!("{to} is {from}")
        });
        parts.push(format!("renamed: {renamed}"));
    }
    if perhaps_renamed.total > 0 {
        let lists = lists();
        let perhaps = lists.few(perhaps_renamed, " and ", |group| {
            let [from, to] = [(old, 0), (new, 1)].map(|(side, index)| {
                lists.few(&group.names[index], ", ", |&at| name(&lists, side.name(at)))
            });
            let in_use = [(&from, "new"), (&to, "old")].into_iter().zip(group.in_use);
            let mut notes: Vec<String> = in_use
                .filter(|(_, in_use)| *in_use)
                .map(|((name, spec), _)| format!("the {spec} spec uses {name} too"))
                .collect();
            if let Some(other) = &group.other_fields {
                notes.push(lists.few(&other.shown, ", ", |field| difference(field, &lists)));
            }
            let notes = match notes.is_empty() {
                true => String::new(),
                false => format!(" ({})", notes.join("; ")),
            };
            format!("{from} → {to}{notes}")
        });
        parts.push(format!("perhaps renamed: {perhaps}"));
    }
    if redefined.total > 0 {
        let lists = lists();
        parts.push(lists.few(redefined, "; ", |(at, change)| {
            let name = name(&lists, old.name(*at));
            format!("scheme {name}: {}", definition(change, &lists))
        }));
    }
    parts.join("; ")
}

/// `` `api_key` and `user` or `oauth` (`read`) ``; `none` for a requirement
/// that asks for nothing.
fn requirement(
    this: &EffectiveRequirement,
    other: &EffectiveRequirement,
    lists: &Lists<'_>,
) -> String {
    if this.is_empty() {
        return "none".to_string();
    }
    let alternatives = novel_first(
        this,
        |alternative| other.binary_search(alternative).is_err(),
        |_| false,
    );
    lists.list(alternatives, this.len(), " or ", |alternative| {
        let nearest = other.nearest(alternative);
        let scopes_there = |name: &str| -> Option<&Vec<String>> {
            let nearest: &SecurityRequirement = nearest?;
            let at = nearest.binary_search_by(|(other, _)| other.as_str().cmp(name));
            at.ok().map(|at| &nearest[at].1)
        };
        let schemes = novel_first(
            alternative,
            |(name, _)| other.find(name).is_none(),
            |(name, scopes)| scopes_there(name) != Some(scopes),
        );
        lists.list(schemes, alternative.len(), " and ", |(name, scopes)| {
            let places = [other.like_name(name), this.like_name(name)];
            let shown = lists.text(&excerpt(name, &places));
            if scopes.is_empty() {
                return shown;
            }
            let there = scopes_there(name);
            let first = novel_first(
                scopes,
                |scope| !other.has_scope(scope),
                |scope| there.is_none_or(|there| there.binary_search(scope).is_err()),
            );
            let scopes = lists.list(first, scopes.len(), ", ", |scope| {
                let places = [other.like_scope(scope), this.like_scope(scope)];
                lists.text(&excerpt(scope, &places))
            });
            format!("{shown} ({scopes})")
        })
    })
}

/// The entries of a list to show, in order. When there are more than fit, those
/// that are `novel`, not on the other side at all, come first, and then those
/// that are `elsewhere`, not at the place compared with this one.
///
/// It looks at no more entries than are shown and than the other side has.
fn novel_first<T>(
    items: &[T],
    novel: impl Fn(&T) -> bool,
    elsewhere: impl Fn(&T) -> bool,
) -> Vec<&T> {
    if items.len() <= MAX_ITEMS {
        return items.iter().collect();
    }
    let mut first = Vec::new();
    let mut rest = Vec::new();
    for item in items {
        work(1);
        if novel(item) {
            first.push(item);
            if first.len() == MAX_ITEMS {
                return first;
            }
        } else {
            rest.push(item);
        }
    }
    let (elsewhere, both): (Vec<_>, Vec<_>) = rest.into_iter().partition(|item| elsewhere(item));
    first.extend(elsewhere);
    first.extend(both);
    first.truncate(MAX_ITEMS);
    first
}

/// `` `flows.password.tokenUrl` `a` → `b` `` for every field that differs.
fn definition(change: &DefinitionChange, lists: &Lists<'_>) -> String {
    let whole = |side: &Definition| match side {
        Definition::Undeclared => "not declared".to_string(),
        Definition::Empty => "no definition".to_string(),
        Definition::Fields(fields) => lists.few(fields, ", ", |(path, text)| {
            format!("{} {}", lists.text(path), lists.text(text))
        }),
    };
    match change {
        DefinitionChange::Fields(fields) => {
            lists.few(fields, ", ", |field| difference(field, lists))
        }
        DefinitionChange::Whole(old, new) => format!("{} → {}", whole(old), whole(new)),
    }
}

fn difference(field: &FieldDifference, lists: &Lists<'_>) -> String {
    let shown = |text: &Option<String>| match text {
        Some(text) => lists.text(text),
        None => "none".to_string(),
    };
    format!(
        "{} {} → {}",
        lists.text(&field.path),
        shown(&field.old),
        shown(&field.new)
    )
}
