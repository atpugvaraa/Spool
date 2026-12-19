//! The three states of a property, once.
//!
//! A property of a selection is never just a value. Every selected object may
//! agree on one value, may agree that the property is not set, or may disagree
//! with the others. Twelve panels in this Inspector grew their own copy of that
//! idea, each with its own `across`, its own words and its own accessors.
//! [`Fold`] is the one type they share: one fold, one set of words, one place
//! where "Mixed" means what it says.
//!
//! # The invariant
//!
//! [`Fold::One`] carries the only value every reading agrees on. When the
//! readings disagree the state is [`Fold::Mixed`], which carries nothing:
//! there is no agreed value to show, and showing one would be a number the
//! user never chose. [`Fold::Unset`] is agreement that the property is absent,
//! which is an answer rather than missing data.
//!
//! # The fold order
//!
//! [`Fold::across`] is order-independent, and `Mixed` absorbs everything: a
//! disagreement can only widen, never narrow, so no later agreement can make
//! the selection uniform again. A value beside an absence is a disagreement
//! too: "set here, not set there" is not agreement on a value.

/// One property across a selection: a value, a disagreement, or an absence.
///
/// Three states, never two. A type with only a value and a nothing would have
/// to invent the third at every row that faced a disagreement, and inventing it
/// per row is how a panel starts showing values the user never chose.
///
/// The state carries nothing in [`Fold::Mixed`] and [`Fold::Unset`], so a
/// caller that matches on it cannot read a value out of a disagreement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fold<T> {
    /// Every reading agrees on this value.
    One(T),
    /// The readings disagree. Carries no value: there is no agreed one.
    Mixed,
    /// Every reading agrees the property is not set.
    Unset,
}

/// The honest default is [`Fold::Unset`]: nothing is known to be set, and
/// nothing claims a value.
///
/// Written by hand rather than derived, because the default carries no `T` and
/// so must not require `T: Default`.
impl<T> Default for Fold<T> {
    fn default() -> Self {
        Self::Unset
    }
}

impl<T> Fold<T> {
    /// The value, when the selection agrees on one.
    pub fn value(self) -> Option<T> {
        match self {
            Self::One(value) => Some(value),
            Self::Mixed | Self::Unset => None,
        }
    }

    /// Whether the selection disagrees about this property.
    pub fn is_mixed(&self) -> bool {
        matches!(self, Self::Mixed)
    }

    /// Whether every reading agrees the property is not set.
    pub fn is_unset(&self) -> bool {
        matches!(self, Self::Unset)
    }

    /// The word the panel shows for a state that is not a value.
    ///
    /// `None` for a value: the value says its own name. One place for the two
    /// words, so no row can invent a fourth.
    pub fn word(&self) -> Option<&'static str> {
        match self {
            Self::One(_) => None,
            Self::Mixed => Some(MIXED),
            Self::Unset => Some(NOT_SET),
        }
    }

    /// Transform the value, keeping the state.
    ///
    /// `f` runs only when there is a value to run it on: a disagreement and an
    /// absence stay themselves, and cannot be turned into a value by mapping.
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Fold<U> {
        match self {
            Self::One(value) => Fold::One(f(value)),
            Self::Mixed => Fold::Mixed,
            Self::Unset => Fold::Unset,
        }
    }
}

impl<T: PartialEq> Fold<T> {
    /// Fold a selection's per-object states into the one state that is honest
    /// for all of them.
    ///
    /// An empty selection has no reading at all, and `Unset` is the honest
    /// answer: nothing is set, and nothing claims to be.
    pub fn across(readings: impl IntoIterator<Item = Fold<T>>) -> Fold<T> {
        let mut readings = readings.into_iter();
        let Some(first) = readings.next() else {
            return Self::Unset;
        };
        readings.fold(first, |state, next| match (state, next) {
            // A disagreement can only ever widen: once two objects differ,
            // no later agreement can make the selection uniform again.
            (Self::Mixed, _) | (_, Self::Mixed) => Self::Mixed,
            (Self::Unset, Self::Unset) => Self::Unset,
            (Self::One(left), Self::One(right)) if left == right => Self::One(left),
            _ => Self::Mixed,
        })
    }

    /// Fold readings that are all present.
    ///
    /// A reading here is an answer, not missing data, so an empty selection is
    /// the only thing that is `Unset`.
    pub fn from_values(readings: impl IntoIterator<Item = T>) -> Fold<T> {
        Self::across(readings.into_iter().map(Fold::One))
    }
}

/// One reading becomes one state: a value, or the absence of one.
impl<T> From<Option<T>> for Fold<T> {
    fn from(reading: Option<T>) -> Self {
        match reading {
            Some(value) => Self::One(value),
            None => Self::Unset,
        }
    }
}

/// `from_iter`/`collect` over per-object readings.
///
/// `None` for an object means "not set on that object", which is an answer
/// rather than missing data, so the fold never has to invent a default.
impl<T: PartialEq> FromIterator<Option<T>> for Fold<T> {
    fn from_iter<I: IntoIterator<Item = Option<T>>>(readings: I) -> Self {
        Self::across(readings.into_iter().map(Fold::from))
    }
}

/// The word for a property the selected objects disagree about.
const MIXED: &str = "Mixed";

/// The word for a property nobody has set.
const NOT_SET: &str = "Not set";

#[cfg(test)]
mod tests {
    use super::*;

    /// A value type that implements neither `Copy`, `Default` nor `PartialEq`'s
    /// friends, to prove the state itself needs none of them.
    #[derive(Debug, PartialEq)]
    struct Opaque;

    #[test]
    fn a_value_is_the_only_state_that_carries_one() {
        assert_eq!(Fold::One(7).value(), Some(7));
        assert_eq!(Fold::<i32>::Mixed.value(), None);
        assert_eq!(Fold::<i32>::Unset.value(), None);
    }

    #[test]
    fn only_the_disagreeing_state_is_mixed() {
        assert!(!Fold::One(7).is_mixed());
        assert!(Fold::<i32>::Mixed.is_mixed());
        assert!(!Fold::<i32>::Unset.is_mixed());
    }

    #[test]
    fn only_the_absent_state_is_unset() {
        assert!(!Fold::One(7).is_unset());
        assert!(!Fold::<i32>::Mixed.is_unset());
        assert!(Fold::<i32>::Unset.is_unset());
    }

    #[test]
    fn the_word_names_the_two_states_that_are_not_values() {
        assert_eq!(Fold::One(7).word(), None);
        assert_eq!(Fold::<i32>::Mixed.word(), Some("Mixed"));
        assert_eq!(Fold::<i32>::Unset.word(), Some("Not set"));
    }

    #[test]
    fn an_empty_selection_has_no_reading() {
        assert_eq!(Fold::<i32>::across([]), Fold::Unset);
        assert_eq!(Fold::<i32>::from_values([]), Fold::Unset);
        let empty: [Option<i32>; 0] = [];
        assert_eq!(empty.into_iter().collect::<Fold<i32>>(), Fold::Unset);
    }

    #[test]
    fn one_reading_is_its_own_state() {
        for state in [Fold::One(1), Fold::Mixed, Fold::Unset] {
            assert_eq!(Fold::across([state]), state);
        }
    }

    #[test]
    fn agreeing_readings_fold_to_one() {
        assert_eq!(
            Fold::across([Fold::One(2), Fold::One(2), Fold::One(2)]),
            Fold::One(2)
        );
    }

    #[test]
    fn disagreeing_readings_fold_to_mixed() {
        assert_eq!(Fold::across([Fold::One(2), Fold::One(3)]), Fold::Mixed);
        assert_eq!(Fold::across([Fold::One(3), Fold::One(2)]), Fold::Mixed);
    }

    #[test]
    fn a_value_beside_an_absence_is_a_disagreement() {
        assert_eq!(Fold::across([Fold::One(2), Fold::Unset]), Fold::Mixed);
        assert_eq!(Fold::across([Fold::Unset, Fold::One(2)]), Fold::Mixed);
    }

    #[test]
    fn all_unset_folds_to_unset() {
        assert_eq!(
            Fold::<i32>::across([Fold::Unset, Fold::Unset, Fold::Unset]),
            Fold::Unset
        );
    }

    #[test]
    fn mixed_absorbs_everything_after_it() {
        assert_eq!(
            Fold::across([Fold::One(1), Fold::One(2), Fold::One(2)]),
            Fold::Mixed
        );
        assert_eq!(Fold::across([Fold::Mixed, Fold::One(2)]), Fold::Mixed);
        assert_eq!(Fold::across([Fold::One(2), Fold::Mixed]), Fold::Mixed);
        assert_eq!(Fold::<i32>::across([Fold::Mixed, Fold::Unset]), Fold::Mixed);
        assert_eq!(Fold::<i32>::across([Fold::Unset, Fold::Mixed]), Fold::Mixed);
    }

    #[test]
    fn the_fold_does_not_depend_on_order() {
        let readings = [Fold::One(1), Fold::One(2), Fold::Unset, Fold::Mixed];
        for first in readings {
            for second in readings {
                assert_eq!(
                    Fold::across([first, second]),
                    Fold::across([second, first]),
                    "{first:?} then {second:?}"
                );
            }
        }
    }

    #[test]
    fn a_state_repeated_is_that_state() {
        for state in [Fold::One(1), Fold::Mixed, Fold::Unset] {
            assert_eq!(Fold::across([state, state, state]), state);
        }
    }

    #[test]
    fn an_option_becomes_a_state() {
        assert_eq!(Fold::from(Some(4)), Fold::One(4));
        assert_eq!(Fold::from(None::<i32>), Fold::Unset);
    }

    #[test]
    fn collecting_options_folds_them() {
        assert_eq!(
            [Some(1), Some(1)].into_iter().collect::<Fold<_>>(),
            Fold::One(1)
        );
        assert_eq!(
            [Some(1), Some(2)].into_iter().collect::<Fold<_>>(),
            Fold::Mixed
        );
        assert_eq!(
            [Some(1), None].into_iter().collect::<Fold<_>>(),
            Fold::Mixed
        );
        assert_eq!(
            [None::<i32>, None].into_iter().collect::<Fold<_>>(),
            Fold::Unset
        );
    }

    #[test]
    fn present_values_fold_without_an_absence() {
        assert_eq!(Fold::from_values([5]), Fold::One(5));
        assert_eq!(Fold::from_values([5, 5]), Fold::One(5));
        assert_eq!(Fold::from_values([5, 6]), Fold::Mixed);
        assert_eq!(Fold::from_values([] as [i32; 0]), Fold::Unset);
    }

    #[test]
    fn map_transforms_the_value() {
        assert_eq!(Fold::One(2).map(|n| n * 3), Fold::One(6));
    }

    #[test]
    fn map_changes_the_type_of_the_value() {
        assert_eq!(
            Fold::One(2).map(|n| n.to_string()),
            Fold::One("2".to_owned())
        );
    }

    #[test]
    fn map_leaves_a_disagreement_and_an_absence_alone() {
        assert_eq!(
            Fold::<i32>::Mixed.map(|n| n.to_string()),
            Fold::<String>::Mixed
        );
        assert_eq!(
            Fold::<i32>::Unset.map(|n| n.to_string()),
            Fold::<String>::Unset
        );
    }

    #[test]
    fn map_never_runs_on_a_value_that_is_not_there() {
        assert_eq!(
            Fold::<i32>::Mixed.map(|_| unreachable!("Mixed carries no value")),
            Fold::<()>::Mixed
        );
        assert_eq!(
            Fold::<i32>::Unset.map(|_| unreachable!("Unset carries no value")),
            Fold::<()>::Unset
        );
    }

    #[test]
    fn states_compare_by_state_and_value() {
        assert_eq!(Fold::One(1), Fold::One(1));
        assert_ne!(Fold::One(1), Fold::One(2));
        assert_ne!(Fold::One(1), Fold::Unset);
        assert_ne!(Fold::<i32>::Unset, Fold::Mixed);
        assert_eq!(Fold::<i32>::Mixed, Fold::Mixed);
    }

    #[test]
    fn the_default_is_unset() {
        assert_eq!(Fold::<i32>::default(), Fold::Unset);
    }

    #[test]
    fn the_default_needs_nothing_from_the_value() {
        assert_eq!(Fold::<Opaque>::default(), Fold::Unset);
    }

    #[test]
    fn a_copyable_value_makes_a_copyable_state() {
        let state = Fold::One(1u8);
        let copy = state;
        assert_eq!(state, copy);
    }

    #[test]
    fn a_state_can_hold_a_value_that_is_not_copy() {
        let state: Fold<String> = [Some("a".to_owned()), Some("a".to_owned())]
            .into_iter()
            .collect();
        assert_eq!(state, Fold::One("a".to_owned()));
    }

    #[test]
    fn the_fold_only_needs_partial_eq() {
        assert_eq!(
            Fold::across([Fold::One(1.5), Fold::One(1.5)]),
            Fold::One(1.5)
        );
        // Equality is the caller's: two NaNs are not equal, so they disagree.
        assert_eq!(
            Fold::across([Fold::One(f32::NAN), Fold::One(f32::NAN)]),
            Fold::Mixed
        );
    }
}
