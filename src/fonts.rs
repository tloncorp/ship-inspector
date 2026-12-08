//! The system's own fonts, set ahead of the ones egui carries.
//!
//! eframe already asks the system for a font when a glyph is missing. This
//! asks it for the two the whole interface is set in.

use eframe::egui::{FontData, FontFamily, FontTweak};
use eframe::epaint::text::{FontInsert, FontPriority, InsertFontFamily, VariationCoords};
use fontique::{
    Collection, CollectionOptions, GenericFamily, QueryFamily, QueryFont, QueryStatus, SourceCache,
    SourceCacheOptions,
};

/// The size most of the interface is set in.
const TEXT: f32 = 13.0;

/// Asked for before the system's monospace font. macOS answers that name
/// with Courier, which is not what it sets its own terminals in.
const MONOSPACE: &[&str] = if cfg!(target_os = "macos") {
    &[".SF NS Mono", "SF Mono", "Menlo"]
} else {
    &[]
};

/// The system's interface font and its monospace font, each to go first in
/// its family. Listing the installed fonts can take hundreds of
/// milliseconds, so this is for a thread of its own.
pub fn system() -> Vec<FontInsert> {
    let mut collection = Collection::new(CollectionOptions {
        shared: false,
        system_fonts: true,
    });
    let mut cache = SourceCache::new(SourceCacheOptions::default());
    let interface = [GenericFamily::SystemUi, GenericFamily::SansSerif].map(QueryFamily::Generic);
    let monospace: Vec<QueryFamily<'_>> = MONOSPACE
        .iter()
        .map(|name| QueryFamily::Named(name))
        .chain([QueryFamily::Generic(GenericFamily::Monospace)])
        .collect();
    [
        (FontFamily::Proportional, &interface[..]),
        (FontFamily::Monospace, &monospace[..]),
    ]
    .into_iter()
    .filter_map(|(family, wanted)| {
        let font = find(&mut collection, &mut cache, wanted)?;
        let name = collection.family_name(font.family.0).unwrap_or("unnamed");
        let name = format!("system {family}: {name}");
        Some(insert(name, font, family))
    })
    .collect()
}

/// The first of the wanted families that has a font egui can use.
fn find(
    collection: &mut Collection,
    cache: &mut SourceCache,
    wanted: &[QueryFamily<'_>],
) -> Option<QueryFont> {
    let mut query = collection.query(cache);
    query.set_families(wanted.iter().copied());
    let mut found = None;
    query.matches_with(|font| {
        if usable(font) {
            found = Some(font.clone());
            QueryStatus::Stop
        } else {
            QueryStatus::Continue
        }
    });
    found
}

/// Whether the interface can be set in this font: it reads, and it has an
/// outline for every printable ASCII character. egui stops the app on a
/// font it was given and cannot read, and draws nothing for a glyph that
/// is in the character map and has no outline.
fn usable(font: &QueryFont) -> bool {
    use skrifa::MetadataProvider as _;

    let Some(charmap) = font.charmap() else {
        return false;
    };
    let Ok(face) = skrifa::FontRef::from_index(font.blob.as_ref(), font.index) else {
        return false;
    };
    let outlines = face.outline_glyphs();
    ('!'..='~').all(|c| {
        charmap
            .map(c)
            .is_some_and(|glyph| glyph != 0 && outlines.get(skrifa::GlyphId::new(glyph)).is_some())
    })
}

fn insert(name: String, font: QueryFont, family: FontFamily) -> FontInsert {
    // A variable font: the regular weight, where that is not its default.
    let mut coords = VariationCoords::new(
        font.synthesis
            .variation_settings()
            .iter()
            .map(|(tag, value)| (tag.to_be_bytes(), *value)),
    );
    let (blob, _) = font.blob.into_raw_parts();
    let mut data = FontData::from_blob(blob, font.index);
    // An optical-size axis rests wherever the font's maker left it, which
    // may be a headline size.
    if let Some(axis) = data
        .variation_axes()
        .iter()
        .find(|axis| axis.tag.to_be_bytes() == *b"opsz")
    {
        coords.push(*b"opsz", TEXT.clamp(axis.range.min, axis.range.max));
    }
    data.tweak = FontTweak {
        coords,
        ..Default::default()
    };
    FontInsert::new(
        &name,
        data,
        vec![InsertFontFamily {
            family,
            priority: FontPriority::Highest,
        }],
    )
}

#[cfg(test)]
mod tests {
    use eframe::egui;

    /// Whatever this machine has, egui takes it: a font it cannot read
    /// would stop the app as it opens.
    #[test]
    fn what_is_found_can_be_laid_out() {
        let ctx = egui::Context::default();
        for font in super::system() {
            ctx.add_font(font);
        }
        let mut output = ctx.run_ui(Default::default(), |ui| {
            ui.label("~zod");
            ui.monospace("0v1.abcde");
        });
        // Nothing here draws the glyphs, and egui objects to that unless told.
        output.textures_delta.clear();
    }
}
