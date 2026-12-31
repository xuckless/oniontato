//! The org settings as a form, drawn from `oniontato_policy::SETTINGS`: the dashboard and the client share it.

use std::{collections::BTreeMap, rc::Rc};

use oniontato_policy::{Group, Kind, Policy, PolicyError, SETTINGS, Setting, Unit, Value};
use parallax::{
    prelude::*,
    widgets::{
        Space, Text,
        generic::{Select, Switch, TextField},
    },
};

use crate::section_label;

/// What a number counts, said after its label.
const UNITS: &[(Unit, &str)] = &[
    (Unit::Bytes, " (bytes)"),
    (Unit::Milliseconds, " (milliseconds)"),
    (Unit::Hours, " (hours)"),
    (Unit::Days, " (days)"),
    (Unit::BitsPerSecond, " (bits per second)"),
];

type OnChange = Rc<dyn Fn(&'static str, Value, &mut Window, &mut App)>;

/// Shows every setting that works and reports each valid change; the caller stores it.
pub struct PolicyForm {
    values: Policy,
    /// What is typed, which may not be a valid value yet.
    drafts: BTreeMap<&'static str, SharedString>,
    problem: Option<PolicyError>,
    on_change: OnChange,
}

impl PolicyForm {
    pub fn new(
        values: Policy,
        on_change: impl Fn(&'static str, Value, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            values,
            drafts: BTreeMap::new(),
            problem: None,
            on_change: Rc::new(on_change),
        }
    }

    fn change(
        &mut self,
        key: &'static str,
        value: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.problem = self.values.set(key, value.clone()).err();
        if self.problem.is_none() {
            (self.on_change)(key, value, window, cx);
        }
        cx.notify();
    }

    fn control(&self, setting: &'static Setting, cx: &mut Context<Self>) -> AnyElement {
        let key = setting.key;
        let problem: Option<SharedString> = self
            .problem
            .as_ref()
            .filter(|problem| problem.key() == key)
            .map(|problem| problem.to_string().into());
        match setting.kind {
            Kind::Flag => Switch::new(key, self.values.flag(key))
                .label(setting.label)
                .on_change(cx.listener(move |this, on: &bool, window, cx| {
                    this.change(key, Value::Flag(*on), window, cx);
                }))
                .into_any_element(),
            Kind::Choice(choices) => {
                let current = self.values.text(key);
                Select::new(
                    key,
                    choices.iter().position(|(value, _)| *value == current),
                    choices.iter().map(|c| c.1),
                )
                .label(setting.label)
                .on_change(
                    cx.listener(move |this, chosen: &Option<usize>, window, cx| {
                        if let Some((value, _)) = chosen.and_then(|at| choices.get(at)) {
                            this.change(key, Value::Text((*value).to_owned()), window, cx);
                        }
                    }),
                )
                .into_any_element()
            }
            Kind::Number { .. } | Kind::Text { .. } | Kind::Picture => {
                let (unit, number) = match setting.kind {
                    Kind::Number { unit, .. } => (
                        UNITS
                            .iter()
                            .find(|row| row.0 == unit)
                            .map_or("", |row| row.1),
                        true,
                    ),
                    _ => ("", false),
                };
                let shown = self
                    .drafts
                    .get(key)
                    .cloned()
                    .unwrap_or_else(|| match number {
                        true => self.values.number(key).to_string().into(),
                        false => self.values.text(key).into(),
                    });
                TextField::new(key, shown)
                    .label(format!("{}{unit}", setting.label))
                    .error(problem)
                    .on_change(cx.listener(move |this, text: &SharedString, window, cx| {
                        this.drafts.insert(key, text.clone());
                        // What isn't a number stays text, which the setting refuses in its own words.
                        let value = match text.parse() {
                            Ok(typed) if number => Value::Number(typed),
                            _ => Value::Text(text.to_string()),
                        };
                        this.change(key, value, window, cx);
                    }))
                    .into_any_element()
            }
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
            let mut settings = SETTINGS
                .iter()
                // Pictures are chosen on the org's own page.
                .filter(|s| s.group == group && s.works && s.kind != Kind::Picture)
                .peekable();
            if settings.peek().is_some() {
                rows.push(section_label(group.label(), window, cx).into_any_element());
            }
            for setting in settings {
                let control = self.control(setting, cx);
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
