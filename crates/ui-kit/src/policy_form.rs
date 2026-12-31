//! The org settings as a form, drawn from `oniontato_policy::SETTINGS`: the dashboard and the client share it.

use std::{collections::BTreeMap, rc::Rc};

use oniontato_policy::{Group, Kind, Policy, PolicyError, SETTINGS, Setting, Unit, Value};
use parallax::{
    prelude::*,
    widgets::{
        Space, Text,
        generic::{Select, Switch},
        text_field::{TextField, TextFieldEvent},
    },
};

use crate::{choice, section_label};

/// What a number counts, said after its label.
const UNITS: &[(Unit, &str)] = &[
    (Unit::Bytes, " (bytes)"),
    (Unit::Milliseconds, " (milliseconds)"),
    (Unit::Hours, " (hours)"),
    (Unit::Days, " (days)"),
    (Unit::BitsPerSecond, " (bits per second)"),
];

/// A typed setting's name, with what its number counts.
fn label(setting: &Setting) -> String {
    let unit = match setting.kind {
        Kind::Number { unit, .. } => UNITS
            .iter()
            .find(|row| row.0 == unit)
            .map_or("", |row| row.1),
        _ => "",
    };
    format!("{}{unit}", setting.label)
}

type OnChange = Rc<dyn Fn(&'static str, Value, &mut Window, &mut App)>;

/// A setting typed as text, and the field that holds what is being typed.
struct Typed {
    input: Entity<TextField>,
    _events: Subscription,
}

/// Shows every setting that works and reports each valid change; the caller stores it.
///
/// Typed settings are committed on Enter or when the field is left. A field whose text differs from the stored value
/// holds a draft, which new values never overwrite.
pub struct PolicyForm {
    values: Policy,
    typed: BTreeMap<&'static str, Typed>,
    on_change: OnChange,
}

/// The settings the form shows.
fn shown(group: Group) -> impl Iterator<Item = &'static Setting> {
    // Pictures are chosen on the org's own page.
    SETTINGS
        .iter()
        .filter(move |s| s.group == group && s.works && s.kind != Kind::Picture)
}

/// What the field of a typed setting says when it holds no draft.
fn stored(values: &Policy, setting: &Setting) -> String {
    match setting.kind {
        Kind::Number { .. } => values.number(setting.key).to_string(),
        _ => values.text(setting.key).to_owned(),
    }
}

impl PolicyForm {
    pub fn new(
        values: Policy,
        on_change: impl Fn(&'static str, Value, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            values,
            typed: BTreeMap::new(),
            on_change: Rc::new(on_change),
        }
    }

    /// The field of a typed setting, made the first time it is shown: setting its text takes a window.
    fn input(
        &mut self,
        setting: &'static Setting,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextField> {
        if let Some(held) = self.typed.get(setting.key) {
            return held.input.clone();
        }
        let text = stored(&self.values, setting);
        let input = cx.new(|cx| {
            let mut input = TextField::new(setting.key, cx).label(label(setting));
            input.set_text(&text, window, cx);
            input
        });
        let events = cx.subscribe_in(
            &input,
            window,
            move |this: &mut Self, _, event, window, cx| {
                if matches!(event, TextFieldEvent::Submit | TextFieldEvent::Blur) {
                    this.commit(setting, window, cx);
                }
            },
        );
        let held = Typed {
            input: input.clone(),
            _events: events,
        };
        self.typed.insert(setting.key, held);
        input
    }

    /// Takes new values from the server: every field without a draft follows them, focused or not.
    pub fn update(&mut self, values: Policy, window: &mut Window, cx: &mut Context<Self>) {
        for (key, held) in &self.typed {
            let Some(setting) = SETTINGS.iter().find(|s| s.key == *key) else {
                continue;
            };
            if held.input.read(cx).text() == stored(&self.values, setting) {
                let text = stored(&values, setting);
                held.input
                    .update(cx, |input, cx| input.set_text(&text, window, cx));
            }
        }
        self.values = values;
        cx.notify();
    }

    /// Commits every draft, for a button that saves: clicking it need not move the focus.
    pub fn commit_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for setting in SETTINGS {
            self.commit(setting, window, cx);
        }
    }

    fn commit(&mut self, setting: &'static Setting, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.typed.get(setting.key).map(|held| held.input.clone()) else {
            return;
        };
        let text = input.read(cx).text().to_owned();
        if text == stored(&self.values, setting) {
            input.update(cx, |input, cx| input.set_invalid(None, cx));
            return;
        }
        // What isn't a number stays text, which the setting refuses in its own words.
        let value = match (setting.kind, text.trim().parse()) {
            (Kind::Number { .. }, Ok(number)) => Value::Number(number),
            _ => Value::Text(text),
        };
        let problem = self.change(setting.key, value, window, cx);
        let accepted = problem.is_none().then(|| stored(&self.values, setting));
        input.update(cx, |input, cx| {
            if let Some(text) = accepted {
                input.set_text(&text, window, cx);
            }
            input.set_invalid(problem.map(|problem| problem.to_string().into()), cx);
        });
    }

    /// Stores and reports a value the setting takes; gives back why it doesn't.
    fn change(
        &mut self,
        key: &'static str,
        value: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<PolicyError> {
        let problem = self.values.set(key, value.clone()).err();
        if problem.is_none() {
            (self.on_change)(key, value, window, cx);
        }
        cx.notify();
        problem
    }

    fn control(
        &mut self,
        setting: &'static Setting,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = setting.key;
        match setting.kind {
            Kind::Flag => Switch::new(key, self.values.flag(key))
                .label(setting.label)
                .on_change(cx.listener(move |this, on: &bool, window, cx| {
                    this.change(key, Value::Flag(*on), window, cx);
                }))
                .into_any_element(),
            Kind::Choice(choices) => {
                let current = self.values.text(key);
                choice(
                    Select::new(
                        key,
                        choices.iter().position(|(value, _)| *value == current),
                        choices.iter().map(|c| c.1),
                    )
                    .label(setting.label)
                    .on_change(cx.listener(
                        move |this, chosen: &Option<usize>, window, cx| {
                            if let Some((value, _)) = chosen.and_then(|at| choices.get(at)) {
                                this.change(key, Value::Text((*value).to_owned()), window, cx);
                            }
                        },
                    )),
                )
                .into_any_element()
            }
            Kind::Number { .. } | Kind::Text { .. } | Kind::Picture => div()
                .flex()
                .flex_col()
                .child(Text::body(label(setting)))
                .child(self.input(setting, window, cx))
                .into_any_element(),
        }
    }
}

impl Render for PolicyForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let gap = Space::Related.px(window, cx);
        let mut rows: Vec<AnyElement> = Vec::new();
        for group in Group::ALL
            .into_iter()
            .filter(|group| *group != Group::Server)
        {
            let mut settings = shown(group).peekable();
            if settings.peek().is_some() {
                rows.push(section_label(group.label(), window, cx).into_any_element());
            }
            for setting in settings {
                let control = self.control(setting, window, cx);
                rows.push(
                    div()
                        .flex()
                        .flex_col()
                        .child(control)
                        .child(Text::caption(setting.help))
                        .into_any_element(),
                );
            }
        }
        div().flex().flex_col().gap(gap).children(rows)
    }
}
