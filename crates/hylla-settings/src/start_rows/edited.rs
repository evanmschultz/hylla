//! One launch's edits applied to a start profile it read: the line that launch fills, with
//! what the edits changed marked on each place. No stored row changes.

use super::{
    CallRow, CallRowWord, Loaded, Resolved, RowHome, StartPart, StartProfile, StartRowsError,
    StartScope, StartWord, TakenOut, component_not_found, corrupt, found_component, screen_names,
};
use crate::db::Transaction;
use crate::launch_call::{CallEditError, LineEdits};
use crate::{ProfileName, SettingsError};

/// One place of an edited line.
pub(super) struct Place {
    /// The component that stands here.
    pub(super) component: ProfileName,
    /// Whether the fill may leave this place out.
    pub(super) optional: bool,
    /// The component's words, with every `--word` given here in place.
    pub(super) words: Vec<StartWord>,
    /// Whether the edits put this component here, by `--use` or `--add`.
    swapped: bool,
    /// The words, counted from zero, a `--word` gave.
    given: Vec<usize>,
    /// The place this stood at in the profile as stored, counted from one; `None` for a
    /// component an `--add` put in.
    stored: Option<usize>,
    /// The `--add` that put this component in, counted from zero in the order given.
    added: Option<usize>,
    /// The component the profile names here, when a `--use` put another in its place.
    swapped_from: Option<ProfileName>,
}

impl Place {
    /// Whether a `--word` gave any of this place's words.
    pub(super) fn words_given(&self) -> bool {
        !self.given.is_empty()
    }
}

/// A start profile's line after one launch's edits.
pub(super) struct EditedLine {
    /// The before text.
    pub(super) before: String,
    /// Whether the edits changed the before text.
    pub(super) before_changed: bool,
    /// The places, in launch order.
    pub(super) places: Vec<Place>,
    /// Whether the edits name the model.
    model_changed: bool,
    /// Each place a `--drop` took out, in the profile's order, with the index in `places` of
    /// the place it stood before.
    dropped: Vec<(usize, Place)>,
}

impl EditedLine {
    /// What the edits took out whole, so no word of the line shows it: the before text when
    /// they emptied it, then each dropped place in the profile's order.
    pub(super) fn taken_out(&self) -> Vec<TakenOut> {
        let emptied = self.before_changed && self.before.is_empty();
        emptied
            .then_some(TakenOut::Before)
            .into_iter()
            .chain(self.dropped.iter().map(|(_, place)| TakenOut::Place {
                place: place.stored.unwrap_or_default(),
                component: place.component.clone(),
            }))
            .collect()
    }

    /// The place that stood at `place` of the profile as stored, counted from one, when the
    /// edits kept it.
    pub(super) fn at_stored(&self, place: usize) -> Option<(usize, &Place)> {
        self.places
            .iter()
            .enumerate()
            .find(|(_, stands)| stands.stored == Some(place))
    }

    /// The places as the start line's checks read them.
    pub(super) fn resolved(&self) -> Vec<Resolved<'_>> {
        self.places
            .iter()
            .map(|place| Resolved {
                component: &place.component,
                optional: place.optional,
                words: &place.words,
            })
            .collect()
    }

    /// Every component the line holds or a `--drop` took out, in no set order, a name as often
    /// as it stands.
    pub(super) fn components(&self) -> impl Iterator<Item = &ProfileName> {
        self.places
            .iter()
            .chain(self.dropped.iter().map(|(_, place)| place))
            .map(|place| &place.component)
    }

    /// The rows a person edits the call by, in line order: each place of the line, and each
    /// place a `--drop` took out where it stood, with `home` naming where each component was
    /// found. Also the index of the row the caller's extra words go before: the row of
    /// `extra_place`, an index into `places`; `None` puts them after the last row.
    pub(super) fn rows(
        &self,
        extra_place: Option<usize>,
        mut home: impl FnMut(&ProfileName) -> RowHome,
    ) -> (Vec<CallRow>, Option<usize>) {
        let mut rows = Vec::with_capacity(self.places.len() + self.dropped.len());
        let mut extra_row = None;
        let mut dropped = self.dropped.iter().peekable();
        let mut row = |place: &Place, taken_out: bool| CallRow {
            component: place.component.clone(),
            home: home(&place.component),
            place: place.stored,
            added: place.added,
            swapped_from: place.swapped_from.clone(),
            dropped: taken_out,
            words_given: place.words_given(),
            words: place
                .words
                .iter()
                .enumerate()
                .map(|(at, word)| CallRowWord {
                    text: shown_word(word),
                    changed: !taken_out && self.changed(place, at),
                })
                .collect(),
        };
        for (at, place) in self.places.iter().enumerate() {
            while let Some((_, gone)) = dropped.next_if(|(before, _)| *before == at) {
                rows.push(row(gone, true));
            }
            if extra_place == Some(at) {
                extra_row = Some(rows.len());
            }
            rows.push(row(place, false));
        }
        for (_, gone) in dropped {
            rows.push(row(gone, true));
        }
        (rows, extra_row)
    }

    /// Whether the edits changed word `word`, counted from zero, of `place`.
    pub(super) fn changed(&self, place: &Place, word: usize) -> bool {
        place.swapped
            || place.given.contains(&word)
            || (self.model_changed
                && place.words.get(word).is_some_and(|parts| {
                    parts
                        .iter()
                        .any(|part| matches!(part, StartPart::Slot(slot) if slot == "model"))
                }))
    }
}

/// The line `profile` makes from the component words in `words`, with no edit.
pub(super) fn unedited(
    profile: &StartProfile,
    words: &Loaded,
) -> Result<EditedLine, SettingsError> {
    let places = profile
        .components
        .iter()
        .enumerate()
        .map(|(at, entry)| {
            let words = words.get(&entry.component).ok_or_else(|| {
                corrupt(
                    "start_components",
                    entry.component.as_str(),
                    "was not loaded for its profile",
                )
            })?;
            Ok(Place {
                component: entry.component.clone(),
                optional: entry.optional,
                words: words.clone(),
                swapped: false,
                given: Vec::new(),
                stored: Some(at + 1),
                added: None,
                swapped_from: None,
            })
        })
        .collect::<Result<Vec<_>, SettingsError>>()?;
    Ok(EditedLine {
        before: profile.before.clone(),
        before_changed: false,
        places,
        model_changed: false,
        dropped: Vec::new(),
    })
}

/// The line `profile` makes from `words` with `edits` applied, reading every component a
/// `--use` or `--add` names in the caller's transaction, as `scope` finds it. Every place an edit names is a place
/// of the profile as stored, counted from one; an `--add` before place `n + 1` goes at the
/// end. Each `--add` goes in before the place it names, in the order given.
pub(super) fn edited(
    tx: &Transaction,
    scope: &StartScope,
    profile: &StartProfile,
    words: &Loaded,
    edits: &LineEdits,
) -> Result<EditedLine, StartRowsError> {
    let mut line = unedited(profile, words)?;
    if edits.is_empty() {
        return Ok(line);
    }
    line.model_changed = edits.model.is_some();
    line.before = edited_before(&profile.before, edits)?;
    line.before_changed = line.before != profile.before;
    let places = line.places.len();
    for (place, name) in &edits.uses {
        let at = place_at("use", *place, places)?;
        let words = component_words(tx, scope, name)?;
        if let Some(stands) = line.places.get_mut(at) {
            let own = std::mem::replace(&mut stands.component, name.clone());
            stands.swapped_from.get_or_insert(own);
            stands.words = words;
            stands.swapped = true;
        }
    }
    for (place, word, text) in &edits.words {
        let at = place_at("word", *place, places)?;
        let Some(stands) = line.places.get_mut(at) else {
            continue;
        };
        let count = stands.words.len();
        let Some(stored) = word.checked_sub(1).and_then(|w| stands.words.get_mut(w)) else {
            return Err(CallEditError::NoWord {
                place: *place,
                word: *word,
                words: count,
            }
            .into());
        };
        *stored = vec![StartPart::Text(text.clone())];
        stands.given.push(word - 1);
    }
    let mut dropped = vec![false; places];
    for place in &edits.drops {
        let at = place_at("drop", *place, places)?;
        if let Some(drop) = dropped.get_mut(at) {
            *drop = true;
        }
    }
    let mut added = Vec::with_capacity(edits.adds.len());
    for (given, (place, name)) in edits.adds.iter().enumerate() {
        let at = place_at("add", *place, places + 1)?;
        let place = Place {
            component: name.clone(),
            optional: false,
            words: component_words(tx, scope, name)?,
            swapped: true,
            given: Vec::new(),
            stored: None,
            added: Some(given),
            swapped_from: None,
        };
        added.push((at, place));
    }
    // Stable, so two components added before one place keep the order they were given in.
    added.sort_by_key(|(at, _)| *at);
    let mut added = added.into_iter().peekable();
    let mut kept = Vec::with_capacity(places + edits.adds.len());
    for (at, place) in std::mem::take(&mut line.places).into_iter().enumerate() {
        while let Some((_, new)) = added.next_if(|(before, _)| *before == at) {
            kept.push(new);
        }
        if dropped.get(at).copied().unwrap_or(false) {
            line.dropped.push((kept.len(), place));
        } else {
            kept.push(place);
        }
    }
    kept.extend(added.map(|(_, new)| new));
    line.places = kept;
    Ok(line)
}

/// A stored word as a person reads it: its text, each slot as its name in braces.
fn shown_word(word: &StartWord) -> String {
    word.iter()
        .map(|part| match part {
            StartPart::Text(text) => text.clone(),
            StartPart::Slot(slot) => format!("{{{slot}}}"),
        })
        .collect()
}

/// The place `place`, counted from one, as an index into `places` places.
fn place_at(flag: &'static str, place: usize, places: usize) -> Result<usize, StartRowsError> {
    if (1..=places).contains(&place) {
        Ok(place - 1)
    } else {
        let places = places - usize::from(flag == "add");
        Err(CallEditError::NoPlace {
            flag,
            place,
            places,
        }
        .into())
    }
}

/// The words of the component `name` as `scope` finds it, read in the caller's transaction.
/// A name that looks like a key value is refused and not shown.
fn component_words(
    tx: &Transaction,
    scope: &StartScope,
    name: &ProfileName,
) -> Result<Vec<StartWord>, StartRowsError> {
    screen_names([name])?;
    found_component(tx, scope, name)?
        .map(|found| found.words)
        .ok_or_else(|| component_not_found(name))
}

/// The before text `before` with the edits' `--unset` names taken out and their `--set` words
/// in: a name it already sets takes the new word in its place, a new name goes at the end.
fn edited_before(before: &str, edits: &LineEdits) -> Result<String, StartRowsError> {
    let name_of = |word: &str| {
        word.split_once('=')
            .map_or(word, |(name, _)| name)
            .to_owned()
    };
    let mut words: Vec<String> = if before.is_empty() {
        Vec::new()
    } else {
        before.split(' ').map(str::to_owned).collect()
    };
    for name in &edits.unset {
        let had = words.len();
        words.retain(|word| name_of(word) != *name);
        if words.len() == had {
            return Err(CallEditError::NotSet { name: name.clone() }.into());
        }
    }
    for (name, word) in &edits.set {
        match words.iter_mut().find(|stored| name_of(stored) == *name) {
            Some(stored) => stored.clone_from(word),
            None => words.push(word.clone()),
        }
    }
    Ok(words.join(" "))
}
