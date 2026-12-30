//! The band above the list: the packed items of the archive side by side.

use valise_core::{EntryId, EntryKind};

use super::{Content, Listing};

/// The narrowest segment that a pointer can hit, in pixels.
const NARROWEST: f32 = 20.;
/// The width that the text "12 more" needs, in pixels.
const MERGED_WIDTH: f32 = 64.;

/// The items at the top of an archive with their sizes.
///
/// If one folder contains everything, the band shows the content of this folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Band {
    /// The items in the order of the band.
    items: Vec<Item>,
    /// The size of each type of content. A type without a file is missing.
    shares: Vec<(Content, u64)>,
    total: u64,
}

#[derive(Clone, Debug, PartialEq)]
struct Item {
    id: EntryId,
    /// The type with the largest part of the size.
    content: Content,
    size: u64,
}

/// A part of the band.
#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    /// One item, or several small ones.
    pub ids: Vec<EntryId>,
    pub content: Content,
    pub size: u64,
    /// The width in pixels.
    pub width: f32,
}

impl Band {
    /// Measures the items. Returns `None` if the archive does not contain sizes.
    pub fn new(listing: &Listing) -> Option<Self> {
        let archive = listing.archive();
        let tops = match listing.only_folder() {
            Some(folder) => &listing.entry(folder).children,
            None => archive.roots(),
        };
        let tops = || tops.iter().filter(|id| !listing.is_metadata(**id));

        // The sizes of each item at the top, separated by the type of content.
        let mut sizes = vec![[0_u64; Content::ALL.len()]; tops().count()];
        let mut owners: Vec<Option<usize>> = vec![None; archive.entries().len()];
        for (number, id) in tops().enumerate() {
            owners[id.index()] = Some(number);
        }
        for (id, entry) in archive.ids().zip(archive.entries()) {
            // A folder always stands before its content.
            let owner = owners[id.index()]
                .or_else(|| entry.parent.and_then(|parent| owners[parent.index()]));
            owners[id.index()] = owner;
            if let (Some(owner), EntryKind::File, false) =
                (owner, entry.kind, listing.is_metadata(id))
            {
                sizes[owner][listing.content(id) as usize] += entry.size.unwrap_or(0);
            }
        }

        let mut items: Vec<Item> = tops()
            .zip(&sizes)
            .map(|(id, sizes)| {
                let size = sizes.iter().sum();
                let largest = Content::ALL
                    .into_iter()
                    .rev()
                    .max_by_key(|content| sizes[*content as usize])
                    .filter(|_| size > 0);
                Item {
                    id: *id,
                    content: largest.unwrap_or_else(|| listing.content(*id)),
                    size,
                }
            })
            .collect();
        items.sort_by_key(|item| (item.content, std::cmp::Reverse(item.size)));
        let share = |content: Content| {
            (
                content,
                sizes.iter().map(|sizes| sizes[content as usize]).sum(),
            )
        };
        let shares: Vec<(Content, u64)> = Content::ALL
            .into_iter()
            .map(share)
            .filter(|(_, size)| *size > 0)
            .collect();
        let total = shares.iter().map(|(_, size)| size).sum();
        (total > 0).then_some(Self {
            items,
            shares,
            total,
        })
    }

    /// Returns the share of each type of content in percent.
    pub fn shares(&self) -> impl Iterator<Item = (Content, f64)> {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a share needs no more precision"
        )]
        self.shares
            .iter()
            .map(|(content, size)| (*content, *size as f64 * 100. / self.total as f64))
    }

    /// Divides the width among the items. Small items of the same type share one
    /// segment.
    pub fn segments(&self, width: f32) -> Vec<Segment> {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a pixel needs no more precision"
        )]
        let ideal = |size: u64| (size as f64 / self.total as f64) as f32 * width;
        let mut segments: Vec<Segment> = Vec::new();
        for group in self.items.chunk_by(|a, b| a.content == b.content) {
            // The items have a falling size, so the small ones are at the end.
            let large = group
                .iter()
                .take_while(|item| ideal(item.size) >= NARROWEST)
                .count();
            // One small item needs no summary.
            let large = if large + 1 == group.len() {
                group.len()
            } else {
                large
            };
            let (large, small) = group.split_at(large);
            segments.extend(large.iter().map(|item| Segment {
                ids: vec![item.id],
                content: item.content,
                size: item.size,
                width: ideal(item.size).max(NARROWEST),
            }));
            if let Some(first) = small.first() {
                let size = small.iter().map(|item| item.size).sum();
                segments.push(Segment {
                    ids: small.iter().map(|item| item.id).collect(),
                    content: first.content,
                    size,
                    width: ideal(size).max(MERGED_WIDTH),
                });
            }
        }
        // The narrow segments took more than their share from the wide ones.
        let excess = segments.iter().map(|segment| segment.width).sum::<f32>() - width;
        let narrowest = |segment: &Segment| {
            if segment.ids.len() > 1 {
                MERGED_WIDTH
            } else {
                NARROWEST
            }
        };
        let spare: f32 = segments
            .iter()
            .map(|segment| segment.width - narrowest(segment))
            .sum();
        if excess > 0. && spare > 0. {
            let factor = (1. - excess / spare).max(0.);
            for segment in &mut segments {
                let narrowest = narrowest(segment);
                segment.width = narrowest + (segment.width - narrowest) * factor;
            }
        }
        segments
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::archive;

    fn band(items: &[(&str, usize)]) -> (Listing, Option<Band>) {
        let data: Vec<(&str, Vec<u8>)> = items
            .iter()
            .map(|(name, size)| (*name, vec![7; *size]))
            .collect();
        let items: Vec<(&str, &[u8])> = data.iter().map(|(name, data)| (*name, &**data)).collect();
        let listing = Listing::new(archive(&items));
        let band = Band::new(&listing);
        (listing, band)
    }

    fn text(listing: &Listing, segments: &[Segment]) -> Vec<String> {
        let text = |segment: &Segment| match &*segment.ids {
            [id] => format!("{} {:.0}", listing.entry(*id).name, segment.width),
            ids => format!("{} more {:.0}", ids.len(), segment.width),
        };
        segments.iter().map(text).collect()
    }

    #[test]
    fn the_width_follows_the_size() {
        let (listing, band) = band(&[
            ("trip/photos/a.jpg", 500),
            ("trip/photos/a.txt", 100),
            ("trip/b.png", 100),
            ("trip/plan.pdf", 300),
        ]);
        let band = band.unwrap();
        assert_eq!(
            text(&listing, &band.segments(1_000.)),
            ["photos 600", "b.png 100", "plan.pdf 300"]
        );
        let shares: Vec<_> = band
            .shares()
            .map(|(content, share)| (content, share.round()))
            .collect();
        assert_eq!(shares, [(Content::Media, 60.), (Content::Documents, 40.)]);
    }

    #[test]
    fn small_items_share_a_segment() {
        let (listing, band) = band(&[
            ("a.jpg", 1_000),
            ("b.jpg", 2),
            ("c.jpg", 1),
            ("d.txt", 1),
            ("e.txt", 2),
            ("f.rs", 1),
        ]);
        let segments = band.unwrap().segments(600.);
        assert_eq!(
            text(&listing, &segments),
            ["a.jpg 452", "2 more 64", "2 more 64", "f.rs 20"]
        );
        let width: f32 = segments.iter().map(|segment| segment.width).sum();
        assert!((width - 600.).abs() < 0.1);
    }

    #[test]
    fn empty_files_need_no_band() {
        assert_eq!(band(&[("a.txt", 0)]).1, None);
        let (listing, band) = band(&[("a.txt", 0), ("b.txt", 5)]);
        assert_eq!(
            text(&listing, &band.unwrap().segments(100.)),
            ["b.txt 80", "a.txt 20"]
        );
    }
}
