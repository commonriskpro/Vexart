//! Form state: named text fields with values, errors, touched/dirty flags, validators and submit.
//! (The TypeScript version also has asynchronous validators; this synchronous frontend has no
//! promise runtime, so validation here is synchronous and an application that needs a server
//! check can `set_error` from its submit handler or a timer.)

use crate::reactive::{batch, create_signal, Signal};
use std::collections::HashMap;
use std::rc::Rc;

/// `(value, all values) -> error`.
type Values = HashMap<String, String>;

pub type Validator = Rc<dyn Fn(&str, &Values) -> Option<String>>;
type FormValidator = Rc<dyn Fn(&Values) -> Values>;

#[derive(Clone, Copy)]
pub struct Field {
    pub value: Signal<String>,
    pub error: Signal<Option<String>>,
    pub touched: Signal<bool>,
}

#[derive(Clone)]
pub struct Form {
    names: Rc<Vec<String>>,
    fields: Rc<Vec<Field>>,
    initial: Rc<Vec<String>>,
    validators: Rc<Vec<Option<Validator>>>,
    form_validator: Option<FormValidator>,
    on_submit: Rc<dyn Fn(HashMap<String, String>)>,
    validate_on_change: bool,
    pub submitting: Signal<bool>,
}

pub struct FormBuilder {
    fields: Vec<(String, String, Option<Validator>)>,
    form_validator: Option<FormValidator>,
    validate_on_change: bool,
}

pub fn form() -> FormBuilder {
    FormBuilder { fields: Vec::new(), form_validator: None, validate_on_change: false }
}

impl FormBuilder {
    pub fn field(mut self, name: &str, initial: &str) -> Self {
        self.fields.push((name.to_owned(), initial.to_owned(), None));
        self
    }

    pub fn validated(mut self, name: &str, initial: &str, v: impl Fn(&str, &HashMap<String, String>) -> Option<String> + 'static) -> Self {
        self.fields.push((name.to_owned(), initial.to_owned(), Some(Rc::new(v))));
        self
    }

    /// A whole-form validator returning `field -> message`.
    pub fn validate_form(mut self, f: impl Fn(&HashMap<String, String>) -> HashMap<String, String> + 'static) -> Self {
        self.form_validator = Some(Rc::new(f));
        self
    }

    pub fn validate_on_change(mut self, on: bool) -> Self {
        self.validate_on_change = on;
        self
    }

    pub fn build(self, on_submit: impl Fn(HashMap<String, String>) + 'static) -> Form {
        let fields: Vec<Field> =
            self.fields.iter().map(|(_, init, _)| Field { value: create_signal(init.clone()), error: create_signal(None), touched: create_signal(false) }).collect();
        Form {
            names: Rc::new(self.fields.iter().map(|f| f.0.clone()).collect()),
            initial: Rc::new(self.fields.iter().map(|f| f.1.clone()).collect()),
            validators: Rc::new(self.fields.iter().map(|f| f.2.clone()).collect()),
            fields: Rc::new(fields),
            form_validator: self.form_validator,
            on_submit: Rc::new(on_submit),
            validate_on_change: self.validate_on_change,
            submitting: create_signal(false),
        }
    }
}

impl Form {
    fn index(&self, name: &str) -> Option<usize> {
        self.names.iter().position(|n| n == name)
    }

    pub fn field(&self, name: &str) -> Field {
        self.fields[self.index(name).unwrap_or_else(|| panic!("no form field {name}"))]
    }

    pub fn values(&self) -> HashMap<String, String> {
        self.names.iter().cloned().zip(self.fields.iter().map(|f| f.value.get_clone_untracked())).collect()
    }

    fn validate_field(&self, i: usize) {
        let Some(v) = &self.validators[i] else { return };
        let all = self.values();
        self.fields[i].error.set(v(&self.fields[i].value.get_clone_untracked(), &all));
    }

    pub fn set_value(&self, name: &str, value: &str) {
        let i = self.index(name).unwrap_or_else(|| panic!("no form field {name}"));
        self.fields[i].value.set(value.to_owned());
        if self.validate_on_change {
            self.validate_field(i);
        }
    }

    pub fn set_error(&self, name: &str, error: Option<&str>) {
        self.field(name).error.set(error.map(str::to_owned));
    }

    /// Mark a field touched (e.g. on blur) and validate it.
    pub fn touch(&self, name: &str) {
        let i = self.index(name).unwrap_or_else(|| panic!("no form field {name}"));
        self.fields[i].touched.set(true);
        self.validate_field(i);
    }

    pub fn dirty(&self, name: &str) -> bool {
        let i = self.index(name).unwrap_or(usize::MAX);
        self.fields.get(i).is_some_and(|f| f.value.get_clone() != self.initial[i])
    }

    pub fn is_valid(&self) -> bool {
        self.fields.iter().all(|f| f.error.with(Option::is_none))
    }

    fn validate_all(&self) -> bool {
        let all = self.values();
        let mut valid = true;
        batch(|| {
            for (i, v) in self.validators.iter().enumerate() {
                if let Some(v) = v {
                    let e = v(&self.fields[i].value.get_clone_untracked(), &all);
                    valid &= e.is_none();
                    self.fields[i].error.set(e);
                }
            }
            if let Some(fv) = &self.form_validator {
                for (k, msg) in fv(&all) {
                    if let Some(i) = self.index(&k) {
                        self.fields[i].error.set(Some(msg));
                        valid = false;
                    }
                }
            }
        });
        valid
    }

    /// Touch every field, validate, and call the submit handler when everything is valid.
    pub fn submit(&self) {
        if self.submitting.get_untracked() {
            return;
        }
        batch(|| self.fields.iter().for_each(|f| f.touched.set(true)));
        if !self.validate_all() {
            return;
        }
        self.submitting.set(true);
        (self.on_submit)(self.values());
        self.submitting.set(false);
    }

    pub fn reset(&self) {
        batch(|| {
            for (i, f) in self.fields.iter().enumerate() {
                f.value.set(self.initial[i].clone());
                f.error.set(None);
                f.touched.set(false);
            }
        });
    }
}
