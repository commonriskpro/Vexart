//! Form state: named text fields with values, errors, touched/dirty flags, validators and submit.
//!
//! Asynchronous validators (the TypeScript `validateAsync`) return a [`Deferred`] that resolves
//! later (a worker thread via `Deferred::spawn`, a timer, or by hand). Like the TypeScript
//! version they run on submit, after every synchronous validator passed, all in parallel;
//! `submitting` stays true until they and the (possibly asynchronous) submit handler finish.

use crate::reactive::{batch, create_signal, Signal};
use crate::tasks::Deferred;
use std::collections::HashMap;
use std::rc::Rc;

/// `(value, all values) -> error`.
type Values = HashMap<String, String>;

/// Synchronous field validator: `(value, all values) -> error message`.
pub type Validator = Rc<dyn Fn(&str, &Values) -> Option<String>>;
type FormValidator = Rc<dyn Fn(&Values) -> Values>;
/// `(value, all values) -> eventual error`.
pub type AsyncValidator = Rc<dyn Fn(&str, &Values) -> Deferred<Option<String>>>;
type Submit = Rc<dyn Fn(HashMap<String, String>) -> Deferred<()>>;

/// One form field: reactive value, error and touched flag.
#[derive(Clone, Copy)]
pub struct Field {
    /// Current text of the field.
    pub value: Signal<String>,
    /// Current error message, `None` when valid.
    pub error: Signal<Option<String>>,
    /// Set once the user left the field or a submit was attempted.
    pub touched: Signal<bool>,
}

/// Form state built by [`form`]: named fields, validators and a submit handler.
#[derive(Clone)]
pub struct Form {
    names: Rc<Vec<String>>,
    fields: Rc<Vec<Field>>,
    initial: Rc<Vec<String>>,
    validators: Rc<Vec<Option<Validator>>>,
    async_validators: Rc<Vec<Option<AsyncValidator>>>,
    generation: Rc<std::cell::Cell<u64>>,
    form_validator: Option<FormValidator>,
    on_submit: Submit,
    validate_on_change: bool,
    /// `true` from a valid `submit` until the handler (and async validators) finish.
    pub submitting: Signal<bool>,
}

/// Builder of a [`Form`]: declare fields and validators, then `build`.
pub struct FormBuilder {
    fields: Vec<(String, String, Option<Validator>)>,
    asyncs: Vec<(String, AsyncValidator)>,
    form_validator: Option<FormValidator>,
    validate_on_change: bool,
}

/// Start building a form.
pub fn form() -> FormBuilder {
    FormBuilder { fields: Vec::new(), asyncs: Vec::new(), form_validator: None, validate_on_change: false }
}

impl FormBuilder {
    /// Declare a field without validator.
    pub fn field(mut self, name: &str, initial: &str) -> Self {
        self.fields.push((name.to_owned(), initial.to_owned(), None));
        self
    }

    /// Declare a field with a synchronous validator.
    pub fn validated(mut self, name: &str, initial: &str, v: impl Fn(&str, &HashMap<String, String>) -> Option<String> + 'static) -> Self {
        self.fields.push((name.to_owned(), initial.to_owned(), Some(Rc::new(v))));
        self
    }

    /// An asynchronous validator for the field `name` (declared with `field` or `validated`),
    /// run on submit after the synchronous ones pass.
    pub fn validated_async(mut self, name: &str, v: impl Fn(&str, &HashMap<String, String>) -> Deferred<Option<String>> + 'static) -> Self {
        self.asyncs.push((name.to_owned(), Rc::new(v)));
        self
    }

    /// A whole-form validator returning `field -> message`.
    pub fn validate_form(mut self, f: impl Fn(&HashMap<String, String>) -> HashMap<String, String> + 'static) -> Self {
        self.form_validator = Some(Rc::new(f));
        self
    }

    /// Also validate a field each time `set_value` changes it (default `false`).
    pub fn validate_on_change(mut self, on: bool) -> Self {
        self.validate_on_change = on;
        self
    }

    /// Build with a synchronous submit handler.
    pub fn build(self, on_submit: impl Fn(HashMap<String, String>) + 'static) -> Form {
        self.build_async(move |values| {
            on_submit(values);
            Deferred::ready(())
        })
    }

    /// Build with a submit handler that finishes later (`submitting` stays true until it does).
    pub fn build_async(self, on_submit: impl Fn(HashMap<String, String>) -> Deferred<()> + 'static) -> Form {
        let fields: Vec<Field> =
            self.fields.iter().map(|(_, init, _)| Field { value: create_signal(init.clone()), error: create_signal(None), touched: create_signal(false) }).collect();
        let names: Vec<String> = self.fields.iter().map(|f| f.0.clone()).collect();
        let async_validators: Vec<Option<AsyncValidator>> = names.iter().map(|n| self.asyncs.iter().rev().find(|(k, _)| k == n).map(|(_, v)| v.clone())).collect();
        Form {
            async_validators: Rc::new(async_validators),
            generation: Rc::default(),
            names: Rc::new(names),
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

    /// The field `name`; panics if it was not declared.
    pub fn field(&self, name: &str) -> Field {
        self.fields[self.index(name).unwrap_or_else(|| panic!("no form field {name}"))]
    }

    /// Snapshot of all field values by name (untracked).
    pub fn values(&self) -> HashMap<String, String> {
        self.names.iter().cloned().zip(self.fields.iter().map(|f| f.value.get_clone_untracked())).collect()
    }

    fn validate_field(&self, i: usize) {
        let Some(v) = &self.validators[i] else { return };
        let all = self.values();
        self.fields[i].error.set(v(&self.fields[i].value.get_clone_untracked(), &all));
    }

    /// Set the value of field `name` (validating it when `validate_on_change` is on); panics if undeclared.
    pub fn set_value(&self, name: &str, value: &str) {
        let i = self.index(name).unwrap_or_else(|| panic!("no form field {name}"));
        self.fields[i].value.set(value.to_owned());
        if self.validate_on_change {
            self.validate_field(i);
        }
    }

    /// Set or clear the error of field `name` by hand (e.g. a server-side error).
    pub fn set_error(&self, name: &str, error: Option<&str>) {
        self.field(name).error.set(error.map(str::to_owned));
    }

    /// Mark a field touched (e.g. on blur) and validate it.
    pub fn touch(&self, name: &str) {
        let i = self.index(name).unwrap_or_else(|| panic!("no form field {name}"));
        self.fields[i].touched.set(true);
        self.validate_field(i);
    }

    /// `true` when the field's value differs from its initial one.
    pub fn dirty(&self, name: &str) -> bool {
        let i = self.index(name).unwrap_or(usize::MAX);
        self.fields.get(i).is_some_and(|f| f.value.get_clone() != self.initial[i])
    }

    /// `true` when no field has an error.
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

    /// Touch every field, validate, and call the submit handler when everything is valid
    /// (asynchronous validators run after the synchronous ones passed).
    pub fn submit(&self) {
        if self.submitting.get_untracked() {
            return;
        }
        batch(|| self.fields.iter().for_each(|f| f.touched.set(true)));
        if !self.validate_all() {
            return;
        }
        self.submitting.set(true);
        let gen = self.generation.get();
        let all = self.values();
        let pending: Vec<(usize, Deferred<Option<String>>)> =
            self.async_validators.iter().enumerate().filter_map(|(i, v)| v.as_ref().map(|v| (i, v(&self.fields[i].value.get_clone_untracked(), &all)))).collect();
        let form = self.clone();
        let remaining = Rc::new(std::cell::Cell::new(pending.len()));
        let found = Rc::new(std::cell::RefCell::new(Vec::<(usize, String)>::new()));
        let finish = {
            let (form, found) = (form.clone(), found.clone());
            move || {
                if form.generation.get() != gen {
                    return;
                }
                let errors = std::mem::take(&mut *found.borrow_mut());
                if !errors.is_empty() {
                    batch(|| errors.into_iter().for_each(|(i, e)| form.fields[i].error.set(Some(e))));
                    form.submitting.set(false);
                    return;
                }
                let done = (form.on_submit)(form.values());
                let f2 = form.clone();
                done.then(move |_| {
                    if f2.generation.get() == gen {
                        f2.submitting.set(false);
                    }
                });
            }
        };
        if pending.is_empty() {
            finish();
            return;
        }
        let finish = Rc::new(finish);
        for (i, d) in pending {
            let (remaining, found, finish) = (remaining.clone(), found.clone(), finish.clone());
            d.then(move |res| {
                if let Some(e) = res {
                    found.borrow_mut().push((i, e.clone()));
                }
                remaining.set(remaining.get() - 1);
                if remaining.get() == 0 {
                    finish();
                }
            });
        }
    }

    /// Restore initial values, clear errors and touched flags, and drop any validation or submit still in flight.
    pub fn reset(&self) {
        // Results of validations and submits still in flight are dropped.
        self.generation.set(self.generation.get() + 1);
        self.submitting.set(false);
        batch(|| {
            for (i, f) in self.fields.iter().enumerate() {
                f.value.set(self.initial[i].clone());
                f.error.set(None);
                f.touched.set(false);
            }
        });
    }
}
