use std::{ffi::CString, marker::PhantomData, ptr::NonNull};

use crate::{Error, Result, error::string_from_ptr};

/// Action returned from an authentication-form handler.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AuthFormResult {
    /// Values were supplied and OpenConnect should submit the form.
    Submit,
    /// The user cancelled authentication.
    Cancelled,
    /// The authentication group changed and the server should return a new form.
    NewGroup,
    /// Form processing failed.
    Error,
}

impl AuthFormResult {
    pub(crate) const fn as_raw(self) -> i32 {
        match self {
            Self::Submit => 0,
            Self::Cancelled => 1,
            Self::NewGroup => 2,
            Self::Error => anyconnect_sys::OC_FORM_RESULT_ERR,
        }
    }
}

/// Borrowed authentication form owned by OpenConnect for a callback's duration.
pub struct AuthForm<'a> {
    raw: NonNull<anyconnect_sys::oc_auth_form>,
    marker: PhantomData<&'a mut anyconnect_sys::oc_auth_form>,
}

impl AuthForm<'_> {
    pub(crate) unsafe fn from_raw(raw: *mut anyconnect_sys::oc_auth_form) -> Option<Self> {
        Some(Self {
            raw: NonNull::new(raw)?,
            marker: PhantomData,
        })
    }

    #[must_use]
    pub fn banner(&self) -> Option<String> {
        // SAFETY: the form owns this string for the callback duration.
        unsafe { string_from_ptr(self.raw.as_ref().banner) }
    }

    #[must_use]
    pub fn message(&self) -> Option<String> {
        // SAFETY: the form owns this string for the callback duration.
        unsafe { string_from_ptr(self.raw.as_ref().message) }
    }

    #[must_use]
    pub fn error(&self) -> Option<String> {
        // SAFETY: the form owns this string for the callback duration.
        unsafe { string_from_ptr(self.raw.as_ref().error) }
    }

    #[must_use]
    pub fn id(&self) -> Option<String> {
        // SAFETY: the form owns this string for the callback duration.
        unsafe { string_from_ptr(self.raw.as_ref().auth_id) }
    }

    #[must_use]
    pub fn method(&self) -> Option<String> {
        // SAFETY: the form owns this string for the callback duration.
        unsafe { string_from_ptr(self.raw.as_ref().method) }
    }

    #[must_use]
    pub fn action(&self) -> Option<String> {
        // SAFETY: the form owns this string for the callback duration.
        unsafe { string_from_ptr(self.raw.as_ref().action) }
    }

    /// Iterates over the mutable form options.
    pub fn options(&mut self) -> FormOptions<'_> {
        // SAFETY: options are linked nodes owned by this form.
        let (next, auth_group) = unsafe {
            (
                self.raw.as_ref().opts,
                self.raw
                    .as_ref()
                    .authgroup_opt
                    .cast::<anyconnect_sys::oc_form_opt>(),
            )
        };
        FormOptions {
            next,
            auth_group,
            remaining: 65_536,
            marker: PhantomData,
        }
    }

    /// Returns whether this is an explicit server challenge form.
    #[must_use]
    pub fn is_challenge(&self) -> bool {
        self.id().as_deref() == Some("challenge")
    }

    /// Returns whether the form contains any field belonging to the second
    /// authentication service.
    #[must_use]
    pub fn has_second_auth(&self) -> bool {
        // SAFETY: options are form-owned nodes live for this callback.
        unsafe { option_list_has_second_auth(self.raw.as_ref().opts, false) }
    }

    /// Returns whether the form contains a second-auth field which is not
    /// suppressed by the selected authentication group.
    #[must_use]
    pub fn has_active_second_auth(&self) -> bool {
        // SAFETY: options are form-owned nodes live for this callback.
        unsafe { option_list_has_second_auth(self.raw.as_ref().opts, true) }
    }

    /// Copies the available authentication-group choices.
    #[must_use]
    pub fn auth_group_choices(&self) -> Vec<Choice> {
        // SAFETY: the group selector is owned by this callback form.
        let group = unsafe { self.raw.as_ref().authgroup_opt };
        // SAFETY: the selector remains live for the callback duration.
        unsafe { choices_from_select(group) }
    }

    /// Copies the currently selected authentication group.
    #[must_use]
    pub fn selected_auth_group(&self) -> Option<Choice> {
        let selection = usize::try_from(self.auth_group_selection()).ok()?;
        self.auth_group_choices().get(selection).cloned()
    }

    /// Returns the currently selected authentication-group index.
    #[must_use]
    pub fn auth_group_selection(&self) -> i32 {
        // SAFETY: the form is live for the callback duration.
        unsafe { self.raw.as_ref().authgroup_selection }
    }

    /// Selects an authentication-group choice for the next submission. Return
    /// [`AuthFormResult::NewGroup`] when changing the group requires a refreshed
    /// server form.
    pub fn set_auth_group_selection(&mut self, selection: usize) -> Result<()> {
        // SAFETY: the group selector is owned by this callback form.
        let group = unsafe { self.raw.as_ref().authgroup_opt };
        let mut group = NonNull::new(group).ok_or(Error::Missing("an authentication group"))?;
        // SAFETY: the selector remains live for the callback duration.
        let choice_count = unsafe { group.as_ref().nr_choices };
        let choice_count = usize::try_from(choice_count)
            .map_err(|_| Error::Invalid("negative authentication-group choice count"))?;
        if selection >= choice_count {
            return Err(Error::Invalid(
                "authentication-group selection is out of range",
            ));
        }
        let selection_raw = i32::try_from(selection)
            .map_err(|_| Error::Invalid("authentication-group selection is too large"))?;
        // SAFETY: the checked index addresses a live, form-owned choice.
        let choice = unsafe { *group.as_ref().choices.add(selection) };
        let choice = NonNull::new(choice).ok_or(Error::Invalid(
            "authentication-group choice is unexpectedly null",
        ))?;
        // SAFETY: the checked choice remains live for the callback.
        let choice_name = NonNull::new(unsafe { choice.as_ref().name }).ok_or(Error::Invalid(
            "authentication-group choice has no protocol value",
        ))?;
        // SAFETY: the choice name is live and OpenConnect validates it against
        // this select option before retaining its own form-owned pointer.
        let code = unsafe {
            anyconnect_sys::openconnect_set_option_value(
                &raw mut group.as_mut().form,
                choice_name.as_ptr(),
            )
        };
        crate::error::check_zero(code, "select authentication group")?;
        // SAFETY: this callback has exclusive access and the index was checked.
        unsafe { self.raw.as_mut().authgroup_selection = selection_raw };
        Ok(())
    }

    /// Selects an authentication group by its protocol value for submission.
    pub fn set_auth_group(&mut self, name: impl AsRef<str>) -> Result<()> {
        let name = name.as_ref();
        let selection = self
            .auth_group_choices()
            .iter()
            .position(|choice| choice.name == name)
            .ok_or(Error::Invalid("unknown authentication-group choice"))?;
        self.set_auth_group_selection(selection)
    }
}

pub struct FormOptions<'a> {
    next: *mut anyconnect_sys::oc_form_opt,
    auth_group: *mut anyconnect_sys::oc_form_opt,
    remaining: usize,
    marker: PhantomData<&'a mut anyconnect_sys::oc_form_opt>,
}

impl<'a> Iterator for FormOptions<'a> {
    type Item = FormOption<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.next.is_null() || self.remaining == 0 {
            return None;
        }
        let current = NonNull::new(self.next)?;
        // SAFETY: current is a form-owned list node.
        self.next = unsafe { current.as_ref().next };
        self.remaining -= 1;
        Some(FormOption {
            raw: current,
            is_auth_group: current.as_ptr() == self.auth_group,
            marker: PhantomData,
        })
    }
}

/// Mutable authentication input owned by an [`AuthForm`].
pub struct FormOption<'a> {
    raw: NonNull<anyconnect_sys::oc_form_opt>,
    is_auth_group: bool,
    marker: PhantomData<&'a mut anyconnect_sys::oc_form_opt>,
}

impl FormOption<'_> {
    #[must_use]
    pub fn kind(&self) -> FormOptionKind {
        // SAFETY: the option remains live while borrowed.
        match unsafe { self.raw.as_ref().type_ } {
            1 => FormOptionKind::Text,
            2 => FormOptionKind::Password,
            3 => FormOptionKind::Select,
            4 => FormOptionKind::Hidden,
            5 => FormOptionKind::Token,
            6 => FormOptionKind::SsoToken,
            7 => FormOptionKind::SsoUser,
            other => FormOptionKind::Unknown(other),
        }
    }

    #[must_use]
    pub fn name(&self) -> Option<String> {
        // SAFETY: the option owns this string while borrowed.
        unsafe { string_from_ptr(self.raw.as_ref().name) }
    }

    #[must_use]
    pub fn label(&self) -> Option<String> {
        // SAFETY: the option owns this string while borrowed.
        unsafe { string_from_ptr(self.raw.as_ref().label) }
    }

    #[must_use]
    pub fn value(&self) -> Option<String> {
        // SAFETY: the option owns this string while borrowed.
        unsafe { string_from_ptr(self.raw.as_ref()._value) }
    }

    #[must_use]
    pub fn flags(&self) -> FormOptionFlags {
        // SAFETY: the option remains live while borrowed.
        FormOptionFlags(unsafe { self.raw.as_ref().flags })
    }

    #[must_use]
    pub const fn is_auth_group(&self) -> bool {
        self.is_auth_group
    }

    #[must_use]
    pub fn is_ignored(&self) -> bool {
        self.flags().contains(FormOptionFlags::IGNORE)
    }

    #[must_use]
    pub fn is_second_auth(&self) -> bool {
        self.flags().contains(FormOptionFlags::SECOND_AUTH)
    }

    #[must_use]
    pub fn is_numeric(&self) -> bool {
        self.flags().contains(FormOptionFlags::NUMERIC)
    }

    /// Sets a value using OpenConnect's allocator and ownership rules.
    pub fn set_value(&mut self, value: impl AsRef<str>) -> Result<()> {
        let value = CString::new(value.as_ref())?;
        // SAFETY: the option is live and OpenConnect copies `value`.
        let code = unsafe {
            anyconnect_sys::openconnect_set_option_value(self.raw.as_ptr(), value.as_ptr())
        };
        crate::error::check_zero(code, "set authentication option")
    }

    /// Copies the choices attached to a select option.
    #[must_use]
    pub fn choices(&self) -> Vec<Choice> {
        if self.kind() != FormOptionKind::Select {
            return Vec::new();
        }
        let select = self
            .raw
            .as_ptr()
            .cast::<anyconnect_sys::oc_form_opt_select>();
        // SAFETY: a select option embeds oc_form_opt as its first field and
        // remains live for this callback.
        unsafe { choices_from_select(select) }
    }

    /// Selects a choice by its protocol value.
    pub fn set_choice(&mut self, name: impl AsRef<str>) -> Result<()> {
        if self.kind() != FormOptionKind::Select {
            return Err(Error::Invalid("authentication option is not a select"));
        }
        let name = name.as_ref();
        if !self.choices().iter().any(|choice| choice.name == name) {
            return Err(Error::Invalid("unknown authentication choice"));
        }
        self.set_value(name)
    }

    /// Selects a choice by its checked index.
    pub fn set_choice_index(&mut self, selection: usize) -> Result<()> {
        let choice = self
            .choices()
            .get(selection)
            .cloned()
            .ok_or(Error::Invalid(
                "authentication choice selection is out of range",
            ))?;
        self.set_choice(choice.name)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FormOptionKind {
    Text,
    Password,
    Select,
    Hidden,
    Token,
    SsoToken,
    SsoUser,
    Unknown(i32),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FormOptionFlags(u32);

impl FormOptionFlags {
    pub const IGNORE: Self = Self(anyconnect_sys::OC_FORM_OPT_IGNORE);
    pub const NUMERIC: Self = Self(anyconnect_sys::OC_FORM_OPT_NUMERIC);
    pub const SECOND_AUTH: Self = Self(anyconnect_sys::OC_FORM_OPT_SECOND_AUTH);

    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Choice {
    pub name: String,
    pub label: String,
    pub auth_type: Option<String>,
    pub override_name: Option<String>,
    pub override_label: Option<String>,
    pub second_auth: bool,
    pub secondary_username: Option<String>,
    pub secondary_username_editable: bool,
    pub no_aaa: bool,
    pub priority: i32,
}

unsafe fn option_list_has_second_auth(
    mut option: *mut anyconnect_sys::oc_form_opt,
    active_only: bool,
) -> bool {
    let mut remaining = 65_536;
    while let Some(current) = NonNull::new(option) {
        // SAFETY: caller guarantees the form-owned option list is live.
        let current = unsafe { current.as_ref() };
        let flags = FormOptionFlags(current.flags);
        if flags.contains(FormOptionFlags::SECOND_AUTH)
            && (!active_only || !flags.contains(FormOptionFlags::IGNORE))
        {
            return true;
        }
        option = current.next;
        remaining -= 1;
        if remaining == 0 {
            break;
        }
    }
    false
}

unsafe fn choices_from_select(select: *mut anyconnect_sys::oc_form_opt_select) -> Vec<Choice> {
    let Some(select) = NonNull::new(select) else {
        return Vec::new();
    };
    // SAFETY: caller guarantees the select option is live.
    let select = unsafe { select.as_ref() };
    if select.nr_choices <= 0 || select.choices.is_null() {
        return Vec::new();
    }
    let count = usize::try_from(select.nr_choices).unwrap_or_default();
    // SAFETY: upstream supplies `count` pointers for this callback.
    unsafe { std::slice::from_raw_parts(select.choices, count) }
        .iter()
        .filter_map(|choice| NonNull::new(*choice))
        .map(|choice| {
            // SAFETY: each choice is owned by the callback form.
            let choice = unsafe { choice.as_ref() };
            Choice {
                name: unsafe { string_from_ptr(choice.name) }.unwrap_or_default(),
                label: unsafe { string_from_ptr(choice.label) }.unwrap_or_default(),
                auth_type: unsafe { string_from_ptr(choice.auth_type) },
                override_name: unsafe { string_from_ptr(choice.override_name) },
                override_label: unsafe { string_from_ptr(choice.override_label) },
                second_auth: choice.second_auth != 0,
                secondary_username: unsafe { string_from_ptr(choice.secondary_username) },
                secondary_username_editable: choice.secondary_username_editable != 0,
                no_aaa: choice.noaaa != 0,
                priority: choice.priority,
            }
        })
        .collect()
}
