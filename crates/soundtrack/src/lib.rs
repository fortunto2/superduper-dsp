//! soundtrack: music and sound under a film, one dramaturgy for both.
//!
//! An [`arc::Arc`] (a stock template or a film's script) is realised into an
//! [`model::Arrangement`] — pooled patterns looped in sections on a
//! [`tempo::TempoMap`] — and into a [`plan::Plan`] of shot slots, so a section
//! change is a cut by construction. [`grid::Grid`] is the music's time as the
//! film sees it, [`form::Form`] the film's time as the music sees it, and
//! [`fit`] moves either onto the other. [`legacy`] is the sdsp-score
//! arranger, ported note for note.

pub mod arc;
pub mod commands;
pub mod doc;
pub mod fit;
pub mod form;
pub mod generate;
pub mod grid;
pub mod grooves;
pub mod humanize;
pub mod legacy;
pub mod library;
pub mod model;
pub mod ost;
pub mod otio;
pub mod plan;
pub mod progressions;
pub mod render;
pub mod rpp;
pub mod smf;
pub mod snapshot;
pub mod style;
pub mod tempo;
pub mod textures;
pub mod theory;
pub mod vocab;
