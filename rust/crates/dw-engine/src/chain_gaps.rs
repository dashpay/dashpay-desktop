//! Blocks a wallet counts as scanned although dash-spv never looked at them:
//! an empty place among the block filters it has stored, or among the block
//! headers, below one that is filled. It takes either for a block without a
//! payment. Chain data stored by an older version can have such a place, and
//! the next scan writes an empty file where one was missing, so nothing looks
//! wrong later.
//!
//! One look at all of dash-spv's files, at the first start with this code and
//! before dash-spv opens them, finds what is left; a later start looks again
//! only when a filter file is missing ([`a_filter_file_is_missing`]). A wallet
//! scanned past an empty place goes back to just below it. The filters from
//! there up are deleted and fetched again. With one among the headers all
//! chain data goes, as in a reset: dash-spv would delete it too, but file by
//! file, which cut short could leave the next empty place. So too with one
//! among the filter headers, which no scan reads. Every wallet then goes back
//! over its last blocks ([`over_a_fork`]).
//!
//! What is left of such a deletion can also show no empty place: filters, and
//! no headers at all ([`only_filters_are_left`]). They all go too.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dash_spv::chain::checkpoints::CHECKPOINT_HEADERS;
use dashcore::BlockHash;
use dw_fs::held_dir::{EntryKind, HeldDir};
use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;
use tokio::sync::watch;

use crate::chain_files::{SetAside, exists, sync_dir, unless_held};
use crate::session::{Manager, NetworkSession, SPV_DIR, blocking_io};
use crate::{EngineError, EngineEvent, WalletId, events::NoticeCode};

/// One kind of dash-spv's `segment_NNNNNN.dat` files: so many items each, one
/// after the other, then a checksum, which dash-spv checks itself. The files
/// of the app's 0.x releases have none until dash-spv adds it, after the look.
struct Store {
    folder: &'static str,
    per_file: u32,
    places: fn(&[u8]) -> Option<Places<'_>>,
}

/// Whether each place of a file holds an item, and what follows the last;
/// `None` for bytes of another form.
type Places<'a> = (Vec<bool>, &'a [u8]);

const FILTERS: Store = Store {
    folder: "filters",
    per_file: 2_000,
    places: filter_places,
};
const HEADERS: Store = Store {
    folder: "block_headers",
    per_file: 10_000,
    places: header_places,
};
const FILTER_HEADERS: Store = Store {
    folder: "filter_headers",
    per_file: 50_000,
    places: filter_header_places,
};
const CHECKSUM: usize = 32;

/// dw-appdb setting (global scope): the look is done.
pub(crate) const LOOKED: &str = "chain_gaps.looked";
/// As [`LOOKED`]: an open wallet goes back, and the user has not heard of it.
/// The look after a repair that failed finds the wallet back already, and SPV
/// can fail to start, or be stopped, after one that worked.
const UNTOLD: &str = "chain_gaps.untold";

/// The heights of the first and the last item missing below a stored one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Gap {
    first: u32,
    last: u32,
}

/// A stored file of a kind.
#[derive(Debug)]
struct Segment {
    number: u32,
    name: String,
    /// Whether it holds an item.
    filled: bool,
}

/// What the look found in one store, the lowest file and gap first.
#[derive(Debug, Default)]
struct Found {
    files: Vec<Segment>,
    gaps: Vec<Gap>,
    /// A file has a form the look does not know: it counts as whole, but the
    /// look not as done.
    unknown: bool,
}

/// Filters as a compact size and the bytes; none: no filter there.
fn filter_places(mut data: &[u8]) -> Option<Places<'_>> {
    let mut take = |n: usize| {
        let (head, rest) = data.split_at_checked(n)?;
        data = rest;
        Some(head)
    };
    let mut places = Vec::with_capacity(FILTERS.per_file as usize);
    for _ in 0..FILTERS.per_file {
        let size = match take(1)?[0] {
            0xfd => u16::from_le_bytes(take(2)?.try_into().ok()?).into(),
            0xfe => u32::from_le_bytes(take(4)?.try_into().ok()?),
            0xff => return None,
            size => size.into(),
        };
        take(usize::try_from(size).ok()?)?;
        places.push(size > 0);
    }
    Some((places, data))
}

/// Headers of 80 bytes and their hash. An empty place holds a header of the
/// highest version and time and a previous hash of ones.
fn header_places(data: &[u8]) -> Option<Places<'_>> {
    let (headers, rest) = data.split_at_checked(HEADERS.per_file as usize * 112)?;
    let empty = |h: &[u8; 112]| h[..4] == i32::MAX.to_le_bytes() && h[4..80] == [0xff; 76];
    let headers = headers.as_chunks::<112>().0.iter();
    Some((headers.map(|h| !empty(h)).collect(), rest))
}

/// Hashes; none is zero.
fn filter_header_places(data: &[u8]) -> Option<Places<'_>> {
    let (hashes, rest) = data.split_at_checked(FILTER_HEADERS.per_file as usize * 32)?;
    let hashes = hashes.as_chunks::<32>().0.iter();
    Some((hashes.map(|h| *h != [0; 32]).collect(), rest))
}

/// The folder at `path`, held open, or `None` without one. One that is a link
/// to a folder elsewhere (another drive) is dash-spv's all the same; a link
/// that leads nowhere just now is an error.
fn hold(path: &Path) -> io::Result<Option<HeldDir>> {
    match unless_held(|| HeldDir::open(path)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound && !exists(path) => Ok(None),
        held => held.map(Some),
    }
}

/// The files in `folder` by number, the lowest first.
fn files(folder: &HeldDir) -> io::Result<Vec<(u32, String)>> {
    let number = |name: &str| {
        (name.strip_prefix("segment_")?.strip_suffix(".dat")?)
            .parse()
            .ok()
    };
    let mut files: Vec<(u32, String)> = (folder.names()?.into_iter())
        .filter_map(|name| Some((number(&name)?, name)))
        .collect();
    files.sort_unstable();
    Ok(files)
}

/// Whether a file is missing between the lowest and the highest filter file.
/// dash-spv deletes damaged chain data file by file, in no order, and takes
/// what is left of a deletion cut short for whole: so this is asked at every
/// start. Among the headers it notices a missing file itself.
fn a_filter_file_is_missing(data_dir: &Path) -> io::Result<bool> {
    let Some(folder) = hold(&data_dir.join(SPV_DIR).join(FILTERS.folder))? else {
        return Ok(false);
    };
    let files = files(&folder)?;
    // As in [`find`], none past the last height there can be.
    let numbers = files
        .iter()
        .map(|(number, _)| *number)
        .filter(|number| heights(&FILTERS, *number).is_some());
    Ok(numbers.clone().zip(numbers.skip(1)).any(|(a, b)| b - a > 1))
}

/// Whether filters are stored and no block header is: what is left of a
/// deletion that began with the headers. dash-spv would start the headers
/// again just below the oldest open wallet, which can be above these filters,
/// store the new filters there, and take the blocks in between for scanned
/// ones without a payment when an older wallet is opened. It stores no filter
/// before the headers up to it, and drops all headers only together with the
/// filters (damage, a fork below the lowest one), so other data never looks
/// like this, but for the first seconds of a new download.
fn only_filters_are_left(data_dir: &Path) -> io::Result<bool> {
    let stored = |store: &Store| {
        let folder = hold(&data_dir.join(SPV_DIR).join(store.folder))?;
        io::Result::Ok(match folder {
            Some(folder) => !files(&folder)?.is_empty(),
            None => false,
        })
    };
    Ok(stored(&FILTERS)? && !stored(&HEADERS)?)
}

/// The headers dash-spv has saved on the device.
#[derive(Debug, Default)]
pub(crate) struct SavedHeaders {
    /// The highest one's height.
    pub last: Option<u32>,
    pub hashes: BTreeMap<u32, BlockHash>,
    pub times: BTreeMap<u32, u32>,
}

/// The last saved header, and those at `heights` that are saved. A file that
/// does not read, or is damaged, says nothing: with the highest one unknown, so is the last. Nor
/// do the headers dash-spv starts with, before it has fetched any.
pub(crate) fn saved_headers(data_dir: &Path, heights: &BTreeSet<u32>) -> io::Result<SavedHeaders> {
    let mut saved = SavedHeaders::default();
    let Some(folder) = hold(&data_dir.join(SPV_DIR).join(HEADERS.folder))? else {
        return Ok(saved);
    };
    let wanted: BTreeSet<u32> = heights.iter().map(|h| h / HEADERS.per_file).collect();
    let files = files(&folder)?;
    let several = files.len() > 1;
    let known = files.into_iter().rev().filter_map(|(number, name)| {
        let (start, _) = self::heights(&HEADERS, number)?;
        Some((number, start, name))
    });
    for (place, (number, start, name)) in known.enumerate() {
        let highest = place == 0;
        if !highest && !wanted.contains(&number) {
            continue;
        }
        let Some(bytes) = read_file(&folder, &name)? else {
            continue;
        };
        let Some((places, rest)) = header_places(&bytes) else {
            continue;
        };
        // dash-spv takes no header of a file with another checksum either. Files of
        // the app's 0.x releases have none.
        let data = &bytes[..bytes.len() - rest.len()];
        if !rest.is_empty() && *rest != blake3::hash(data).as_bytes()[..] {
            tracing::warn!(
                name,
                "a file of saved headers is damaged: its headers are not known"
            );
            continue;
        }
        let stored = (start..).zip(&places).filter(|(_, there)| **there);
        let fetched = several || stored.clone().count() > CHECKPOINT_HEADERS;
        for (height, _) in stored {
            if highest && fetched {
                saved.last = Some(height);
            }
            if heights.contains(&height) {
                let header = &bytes[(height - start) as usize * 112..][..112];
                let hash = BlockHash::from_slice(&header[80..]).expect("32 bytes");
                saved.hashes.insert(height, hash);
                let time = header[68..72].try_into().expect("4 bytes");
                saved.times.insert(height, u32::from_le_bytes(time));
            }
        }
    }
    Ok(saved)
}

/// The first and the last height a file of `store` holds.
fn heights(store: &Store, number: u32) -> Option<(u32, u32)> {
    let start = number.checked_mul(store.per_file)?;
    Some((start, start.checked_add(store.per_file - 1)?))
}

/// The bytes of a stored file, or `None` for what is no regular file: a
/// link's target is never read, and nothing here waits for a pipe.
fn read_file(folder: &HeldDir, name: &str) -> io::Result<Option<Vec<u8>>> {
    let bytes = unless_held(|| {
        let mut bytes = Vec::new();
        folder.open_regular(name)?.read_to_end(&mut bytes)?;
        Ok(bytes)
    });
    match bytes {
        // Refused by us, not by the system. A folder there stays an error, as
        // for dash-spv.
        Err(e)
            if e.kind() == io::ErrorKind::PermissionDenied
                && e.raw_os_error().is_none()
                && folder.entry(name)?.0 != EntryKind::Dir =>
        {
            Ok(None)
        }
        bytes => bytes.map(Some),
    }
}

/// What is missing between the lowest and the highest item of `store`. What
/// is still to be fetched is not: it lies above, or below while older history
/// is added. That a wallet was scanned further than the highest says nothing:
/// dash-spv stores its files every few seconds, a wallet's checkpoint at once,
/// and the app can be ended in between. What is no regular file holds nothing.
/// `read` hears the size of each file read; an error of its ends the look.
fn find(
    folder: Option<&HeldDir>,
    store: &Store,
    read: &dyn Fn(u64) -> io::Result<()>,
) -> io::Result<Found> {
    let mut found = Found::default();
    let Some(folder) = folder else {
        return Ok(found);
    };
    // The first of the empty places not yet followed by an item.
    let mut empty: Option<u32> = None;
    // Where the next file starts, once an item was seen.
    let mut next: Option<u32> = None;
    for (number, name) in files(folder)? {
        // Past the last height there can be, as every file after it.
        let Some((start, last)) = heights(store, number) else {
            break;
        };
        if let Some(missing) = next.filter(|next| *next < start) {
            empty.get_or_insert(missing);
        }
        #[cfg(test)]
        tests::wait_at(folder, &name);
        let bytes = read_file(folder, &name)?;
        read(bytes.as_ref().map_or(0, |bytes| bytes.len() as u64))?;
        let Some(bytes) = bytes else {
            let first = empty.take().unwrap_or(start);
            found.gaps.push(Gap { first, last });
            next = Some(last.saturating_add(1));
            found.files.push(Segment {
                number,
                name,
                filled: false,
            });
            continue;
        };
        let places = (store.places)(&bytes)
            .filter(|(_, rest)| rest.is_empty() || rest.len() == CHECKSUM)
            .map(|(places, _)| places);
        found.unknown |= places.is_none();
        let places = places.unwrap_or_else(|| vec![true; store.per_file as usize]);
        found.files.push(Segment {
            number,
            name,
            filled: places.contains(&true),
        });
        let mut seen = next.is_some();
        for (height, stored) in (start..=last).zip(places) {
            if !stored {
                if seen {
                    empty.get_or_insert(height);
                }
                continue;
            }
            seen = true;
            if let Some(first) = empty.take() {
                let last = height - 1;
                found.gaps.push(Gap { first, last });
            }
        }
        next = seen.then(|| last.saturating_add(1));
    }
    Ok(found)
}

/// Deletes the filters `found` in `folder` from the file that holds `height`,
/// the first missing one if any, up, and every file without a filter: a number
/// missing beside one is no gap, and no later start may take it for one. Those
/// go first, which leaves every gap as it is, then the highest. So whatever
/// ends it halfway, the next look finds what is left of the same gaps, or none
/// and a filter in the highest file: dash-spv goes on above that one, and would
/// start over from an empty file.
fn cut(data_dir: &Path, folder: &HeldDir, found: &Found, height: Option<u32>) -> io::Result<()> {
    let above = |file: &&Segment| height.is_some_and(|h| file.number >= h / FILTERS.per_file);
    let (filled, empty): (Vec<_>, Vec<_>) = found.files.iter().partition(|file| file.filled);
    let filled = filled.into_iter().filter(above);
    for file in empty.into_iter().chain(filled.rev()) {
        unless_held(|| folder.remove(&file.name))?;
        crate::chain_files::cut(data_dir, "chain_gaps.cut")?;
    }
    Ok(())
}

/// The checkpoint just below what a wallet, scanned to `synced`, was scanned
/// past, if anything.
fn back_to(gaps: &[Gap], synced: u32, birth: u32) -> Option<u32> {
    (gaps.iter())
        .filter(|gap| synced >= gap.first && birth <= gap.last)
        .map(|gap| gap.first.max(birth).saturating_sub(1))
        .filter(|checkpoint| *checkpoint < synced)
        .min()
}

/// As [`back_to`], for blocks a fork replaced while the app was closed. dash-spv
/// tells one from the headers it has stored: without them the wallet scans
/// more blocks again than ChainLocks leave open to a fork.
fn over_a_fork(synced: u32, birth: u32) -> Option<u32> {
    let checkpoint = synced.saturating_sub(100).max(birth.saturating_sub(1));
    (checkpoint < synced).then_some(checkpoint)
}

/// What the look found, and the folders it looked at: `spv`, then the one of
/// each store.
struct Look {
    folders: [(PathBuf, Option<HeldDir>); 4],
    /// [`only_filters_are_left`].
    left: bool,
    filters: Found,
    headers: Found,
    filter_headers: Found,
}

fn replaced() -> io::Error {
    io::Error::other("the chain data was replaced meanwhile")
}

impl Look {
    /// Reads no file of `spv` in `data_dir`.
    fn at(data_dir: &Path) -> io::Result<Self> {
        let spv = data_dir.join(SPV_DIR);
        let folder = |path: PathBuf| io::Result::Ok((path.clone(), hold(&path)?));
        Ok(Self {
            folders: [
                folder(spv.clone())?,
                folder(spv.join(FILTERS.folder))?,
                folder(spv.join(HEADERS.folder))?,
                folder(spv.join(FILTER_HEADERS.folder))?,
            ],
            left: only_filters_are_left(data_dir)?,
            filters: Found::default(),
            headers: Found::default(),
            filter_headers: Found::default(),
        })
    }

    /// Looks through `spv` in `data_dir`. `read` hears how many bytes of how
    /// many it has read, and can end it with an error.
    fn through(data_dir: &Path, read: &dyn Fn(u64, u64) -> io::Result<()>) -> io::Result<Self> {
        let Self { folders, left, .. } = Self::at(data_dir)?;
        let mut size = 0;
        for folder in folders[1..]
            .iter()
            .filter_map(|(_, folder)| folder.as_ref())
        {
            for (_, name) in files(folder)? {
                size += folder.entry(&name)?.1;
            }
        }
        let done = Cell::new(0);
        let read = |bytes| {
            done.set(done.get() + bytes);
            read(done.get(), size)
        };
        let [_, filters, headers, filter_headers] = &folders;
        Ok(Self {
            filters: find(filters.1.as_ref(), &FILTERS, &read)?,
            headers: find(headers.1.as_ref(), &HEADERS, &read)?,
            filter_headers: find(filter_headers.1.as_ref(), &FILTER_HEADERS, &read)?,
            folders,
            left,
        })
    }

    /// An error if a folder is another one by now: only what was looked at is
    /// deleted, and noted as looked at.
    fn unchanged(&self) -> io::Result<()> {
        for (path, looked_at) in &self.folders {
            let same = match (looked_at, hold(path)?) {
                (Some(looked_at), Some(now)) => looked_at.same(&now)?,
                (looked_at, now) => looked_at.is_none() && now.is_none(),
            };
            if !same {
                return Err(replaced());
            }
        }
        Ok(())
    }

    /// Deletes what a scan could pass over again: everything without headers
    /// or with a gap among them, or the filters from the lowest gap up.
    fn repair(self, data_dir: &Path) -> io::Result<()> {
        if self.every_file() {
            let ready = move || {
                self.unchanged()?;
                // Windows moves no folder that is held open.
                drop(self);
                Ok(())
            };
            SetAside::take(data_dir, ready)?.map_or(Ok(()), SetAside::delete)?;
            #[cfg(test)]
            tests::deleted();
            // As below. An empty one is made as dash-spv's config is checked.
            return match hold(&data_dir.join(SPV_DIR))? {
                Some(folder) if !folder.names()?.is_empty() => Err(replaced()),
                _ => Ok(()),
            };
        }
        self.unchanged()?;
        if let Some(folder) = &self.folders[1].1 {
            let height = self.filters.gaps.first().map(|gap| gap.first);
            cut(data_dir, folder, &self.filters, height)?;
            #[cfg(test)]
            tests::deleted();
        }
        // One put there meanwhile lost nothing, but nobody has looked at it.
        self.unchanged()
    }

    fn every_file(&self) -> bool {
        self.left || !(self.headers.gaps.is_empty() && self.filter_headers.gaps.is_empty())
    }
}

impl NetworkSession {
    /// The one look for blocks passed over, and the wallets' way back to them
    /// (module doc). dash-spv must not run, nor start after an error: it
    /// would scan past them again, or delete what shows them. `cancel` ends
    /// the look, not a repair.
    pub(crate) async fn repair_chain_gaps(
        &self,
        manager: &Manager,
        cancel: Option<&watch::Receiver<bool>>,
    ) -> Result<(), EngineError> {
        let looked = self.appdb_op(|db| db.setting(dw_appdb::GLOBAL_SCOPE, LOOKED));
        let looked = looked.await?.is_some();
        let dir = self.data_dir().to_path_buf();
        let rest = move || {
            io::Result::Ok((
                a_filter_file_is_missing(&dir)?,
                only_filters_are_left(&dir)?,
            ))
        };
        let (missing, left) = blocking_io(&self.rt, self.data_dir(), "chain data", rest).await??;
        if looked && left {
            // Every start looks for a missing file: one that is missing now went
            // with the headers. Only an older version could scan a wallet past
            // one and lose the headers in the same run.
            tracing::warn!("block filters are stored without headers: all chain data goes");
            let dir = self.data_dir().to_path_buf();
            let look = move || Look::at(&dir);
            let look = blocking_io(&self.rt, self.data_dir(), "chain data", look).await??;
            return self.repair_gaps(manager, look).await;
        }
        if looked && !missing {
            return Ok(());
        }
        if looked {
            tracing::warn!("a stored filter file is missing: the chain data is looked through");
            // A repair cut short can leave no number missing, but a gap lower down.
            self.appdb_op(|db| db.set_setting_durable(dw_appdb::GLOBAL_SCOPE, LOOKED, None))
                .await?;
        }
        let (dir, hub) = (self.data_dir().to_path_buf(), Arc::clone(&self.hub));
        let mut cancel = cancel.cloned();
        let cancelled = cancel.clone();
        let check = hub.tracker().check_number();
        let look = move || {
            // It ends at the next file, and the next start looks again.
            let read = |done, size| {
                if (cancelled.as_ref()).is_some_and(|cancel| *cancel.borrow()) {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                hub.data_checked(check, done, size);
                Ok(())
            };
            let look = Look::through(&dir, &read)?;
            look.unchanged()?;
            io::Result::Ok(look)
        };
        let look = blocking_io(&self.rt, self.data_dir(), "chain data", look);
        // A stop of SPV, a quit too, waits for no file: a system that never
        // answers would hold both up. The look only reads, and nothing takes
        // what it finds then.
        let stopped = async {
            match &mut cancel {
                Some(cancel) => drop(cancel.wait_for(|cancel| *cancel).await),
                None => std::future::pending().await,
            }
        };
        let look = tokio::select! {
            look = look => look??,
            () = stopped => return Err(io::Error::from(io::ErrorKind::Interrupted).into()),
        };
        let stores = [&look.filters, &look.headers, &look.filter_headers];
        let unknown = stores.iter().any(|found| found.unknown);
        if missing || look.left || stores.iter().any(|found| !found.gaps.is_empty()) {
            self.repair_gaps(manager, look).await?;
        }
        if unknown {
            // dash-spv converts such a file, or deletes all chain data file by
            // file: the next start looks at what is there then.
            tracing::warn!(
                "a chain data file has a form the look does not know: the next start looks again"
            );
            return Ok(());
        }
        if let Err(e) = self.store_looked().await {
            // Nothing is left to find: the next start only looks in vain.
            tracing::warn!(error = %e, "could not store that the chain data was looked through");
        }
        Ok(())
    }

    /// Once SPV runs, so that they are being fetched, whichever look found
    /// them. After an error the next start tells.
    pub(crate) async fn tell_of_missed_blocks(&self) -> Result<(), EngineError> {
        crate::chain_files::cut(self.data_dir(), "chain_gaps.untold")?;
        let untold = self.appdb_op(|db| db.setting(dw_appdb::GLOBAL_SCOPE, UNTOLD));
        if untold.await?.is_none() {
            return Ok(());
        }
        self.sink.emit(EngineEvent::Notice {
            network: Some(self.network.clone()),
            code: NoticeCode::BlocksMissed,
            detail: String::new(),
        });
        self.appdb_op(|db| db.set_setting_durable(dw_appdb::GLOBAL_SCOPE, UNTOLD, None))
            .await
    }

    /// After the deletions are on disk, those of a run cut short too, and the
    /// new name of a folder deleted as a whole: a power cut must not bring an
    /// empty place back that nothing looks for.
    async fn store_looked(&self) -> Result<(), EngineError> {
        let dir = self.data_dir().to_path_buf();
        let sync = move || {
            match sync_dir(&dir.join(SPV_DIR).join(FILTERS.folder)) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                synced => synced?,
            }
            sync_dir(&dir)
        };
        blocking_io(&self.rt, self.data_dir(), "chain data", sync).await??;
        self.appdb_op(|db| db.set_setting_durable(dw_appdb::GLOBAL_SCOPE, LOOKED, Some("1")))
            .await
    }

    async fn repair_gaps(&self, manager: &Manager, look: Look) -> Result<(), EngineError> {
        // No wallet opens or closes between the lists below.
        let _wallets = self.wallet_lifecycle.hold().await;
        let every_file = look.every_file();
        let gaps = [&look.filters.gaps[..], &look.headers.gaps].concat();
        let (filters, headers, filter_headers) = (
            look.filters.gaps.len(),
            look.headers.gaps.len(),
            look.filter_headers.gaps.len(),
        );
        // From how far a wallet was ever scanned, its place in a replay below
        // that: a look repeated after an error leads no further back.
        let goes_back = |scanned, birth| {
            let fork = every_file.then(|| over_a_fork(scanned, birth)).flatten();
            back_to(&gaps, scanned, birth).into_iter().chain(fork).min()
        };
        let replay = self.live()?.replay;
        let wallets: Vec<(WalletId, u32, u32)> = {
            let wm = manager.wallet_manager_arc();
            let wm = wm.read().await;
            (wm.get_all_wallet_infos().iter())
                .map(|(id, info)| {
                    let core = &info.core_wallet;
                    (WalletId(*id), core.synced_height(), core.birth_height())
                })
                .collect()
        };
        let mut missed = false;
        let mut open: Vec<(WalletId, u32)> = Vec::new();
        for (wallet, synced, birth) in wallets {
            let target = replay.get(wallet).await?.map_or(0, |record| record.target);
            let scanned = synced.max(target);
            missed |= back_to(&gaps, synced, birth).is_some();
            let checkpoint = goes_back(scanned, birth).filter(|checkpoint| *checkpoint < synced);
            open.extend(checkpoint.map(|checkpoint| (wallet, checkpoint)));
        }
        // Not of a closed wallet: it goes back when it is opened, and nothing
        // waits now.
        if missed {
            self.appdb_op(|db| db.set_setting_durable(dw_appdb::GLOBAL_SCOPE, UNTOLD, Some("1")))
                .await?;
        }
        // Stored before anything is deleted: a quit in between scans again.
        for (wallet, checkpoint) in &open {
            self.record_rewind(manager, *wallet, *checkpoint).await?;
        }
        let closed = self.record_closed_rewinds(goes_back).await?;
        // Lowered before it too: should the deletion fail halfway, the next
        // SPV start of this session finds the wallets back already.
        for (wallet, checkpoint) in &open {
            self.rewind_recorded(manager, *wallet, *checkpoint).await?;
            self.refresh_wallet_state(manager, *wallet).await;
        }
        let dir = self.data_dir().to_path_buf();
        let delete = move || look.repair(&dir);
        blocking_io(&self.rt, self.data_dir(), "chain data", delete).await??;
        tracing::warn!(
            filters,
            headers,
            filter_headers,
            wallets = open.len() + closed,
            "the stored chain data is repaired: a wallet scanned past an empty place goes back to it"
        );
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::{Condvar, Mutex};

    use super::*;

    /// The files a look waits at, and whether it is there.
    static HELD: Mutex<Vec<(PathBuf, bool)>> = Mutex::new(Vec::new());
    static CHANGED: Condvar = Condvar::new();

    /// Holds every look at `file`, until this goes.
    pub(crate) struct Hold(PathBuf);

    impl Hold {
        pub(crate) fn at(file: PathBuf) -> Self {
            HELD.lock().unwrap().push((file.clone(), false));
            Self(file)
        }

        /// Returns once a look waits there.
        pub(crate) fn reached(&self) {
            let waiting = |held: &mut Vec<_>| !held.contains(&(self.0.clone(), true));
            let limit = std::time::Duration::from_secs(60);
            let held = HELD.lock().unwrap();
            let (_held, waited) = CHANGED.wait_timeout_while(held, limit, waiting).unwrap();
            assert!(!waited.timed_out(), "no look came to {:?}", self.0);
        }
    }

    impl Drop for Hold {
        fn drop(&mut self) {
            let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
            held.retain(|(file, _)| *file != self.0);
            CHANGED.notify_all();
        }
    }

    pub(super) fn wait_at(folder: &HeldDir, name: &str) {
        let here = |file: &Path| {
            let same = |held: HeldDir| held.same(folder).unwrap();
            file.ends_with(name) && HeldDir::open(file.parent().unwrap()).is_ok_and(same)
        };
        let there = |held: &mut Vec<(PathBuf, bool)>| {
            let held = held.iter_mut().find(|(held, _)| here(held));
            held.map(|(_, reached)| std::mem::replace(reached, true))
        };
        let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
        while let Some(known) = there(&mut held) {
            if !known {
                CHANGED.notify_all();
            }
            held = CHANGED.wait(held).unwrap_or_else(|e| e.into_inner());
        }
    }

    thread_local! {
        /// Runs once a repair on this thread has deleted what it had to.
        static DELETED: Cell<Option<Box<dyn FnOnce()>>> = const { Cell::new(None) };
    }

    pub(super) fn deleted() {
        if let Some(act) = DELETED.take() {
            act();
        }
    }

    /// `link(to, at)` makes a link to a folder, `unlink(at)` removes one.
    #[cfg(windows)]
    use std::fs::remove_dir as unlink;
    #[cfg(unix)]
    use std::{fs::remove_file as unlink, os::unix::fs::symlink as link};
    #[cfg(windows)]
    fn link(to: PathBuf, at: &Path) -> io::Result<()> {
        // Needs no rights, unlike a symlink.
        let mut mklink = std::process::Command::new("cmd");
        let made = mklink
            .args(["/c", "mklink", "/J"])
            .args([at, &to])
            .status()?;
        made.success()
            .then_some(())
            .ok_or(io::ErrorKind::Other.into())
    }

    const ALL: u32 = FILTERS.per_file;

    /// A filter file with a filter at the places for which `stored` says so.
    pub(crate) fn write(data_dir: &Path, number: u32, stored: impl Fn(u32) -> bool) {
        let mut bytes = Vec::new();
        for place in 0..FILTERS.per_file {
            match place % 500 {
                _ if !stored(place) => bytes.push(0),
                0 => bytes.extend([[0xfe, 0, 0, 1, 0].as_slice(), &[0; 65_536]].concat()),
                1 => bytes.extend([[0xfd, 0x2c, 0x01].as_slice(), &[0; 300]].concat()),
                2 => bytes.extend([[3].as_slice(), &[1; 3]].concat()),
                _ => bytes.extend([1, 0]),
            }
        }
        store(data_dir, &FILTERS, number, bytes);
        write_genesis(data_dir);
    }

    /// The header file dash-spv stores before any filter: the first block
    /// alone, without the checksum, unless there is one.
    fn write_genesis(data_dir: &Path) {
        use dash_spv::types::HashedBlockHeader;
        let file = path(data_dir, &HEADERS, 0);
        let folder = file.parent().unwrap();
        std::fs::create_dir_all(folder).unwrap();
        if std::fs::read_dir(folder).unwrap().next().is_some() {
            return;
        }
        let genesis = dashcore::blockdata::constants::genesis_block(dashcore::Network::Regtest);
        let mut bytes = dashcore::consensus::serialize(&HashedBlockHeader::from(genesis.header));
        let none = dashcore::block::Header {
            version: dashcore::block::Version::from_consensus(i32::MAX),
            prev_blockhash: dashcore::BlockHash::from_byte_array([0xff; 32]),
            merkle_root: dashcore::hashes::sha256d::Hash::from_byte_array([0xff; 32]).into(),
            time: u32::MAX,
            bits: dashcore::CompactTarget::from_consensus(u32::MAX),
            nonce: u32::MAX,
        };
        let none = dashcore::consensus::serialize(&HashedBlockHeader::from(none));
        bytes.extend(none.repeat(HEADERS.per_file as usize - 1));
        std::fs::write(file, bytes).unwrap();
    }

    /// Full filter files `0..count` without their checksums, as an older
    /// version stored them: dash-spv adds them when it opens the files.
    pub(crate) fn write_unchecked(data_dir: &Path, count: u32) {
        let folder = data_dir.join(SPV_DIR).join(FILTERS.folder);
        std::fs::create_dir_all(&folder).unwrap();
        let filters = [1, 0].repeat(FILTERS.per_file as usize);
        for number in 0..count {
            std::fs::write(folder.join(format!("segment_{number:06}.dat")), &filters).unwrap();
        }
        write_genesis(data_dir);
        let version = data_dir.join(SPV_DIR).join("version.json");
        std::fs::write(version, r#"{"version": 3}"#).unwrap();
    }

    /// dash-spv's own store, filled as it fills it: from below as it syncs,
    /// downwards when older filters are kept beside the new ones, and anew
    /// from a restored wallet's birth. At no time is a file missing in it.
    #[tokio::test]
    async fn filters_as_dash_spv_stores_them_miss_no_file() {
        use dash_spv::test_utils::{FilterStorage, PersistentFilterStorage, PersistentStorage};
        let dir = tempfile::tempdir().unwrap();
        let spv = dir.path().join(SPV_DIR);
        let mut store = PersistentFilterStorage::open(&spv).await.unwrap();
        let upwards = |from: u32, to: u32| (from..to).collect::<Vec<_>>();
        let downwards = |from: u32, to: u32| (from..to).rev().collect::<Vec<_>>();
        let mut most = 0;
        for (heights, anew) in [
            (upwards(21_500, 31_000), false),
            (downwards(9_000, 21_500), false),
            (upwards(31_000, 35_000), false),
            (upwards(3_000, 19_000), true),
        ] {
            if anew {
                store.clear_filters().await.unwrap();
            }
            for height in heights {
                store.store_filter(height, &[1]).await.unwrap();
                if height % 700 == 0 {
                    store.persist(&spv).await.unwrap();
                }
                if height % 50 == 0 {
                    assert!(!a_filter_file_is_missing(dir.path()).unwrap(), "{height}");
                    most = most.max(numbers(dir.path()).len());
                }
            }
        }
        assert!(most > 10, "{most}");
    }

    /// dash-spv's own stores, saved after each step as it saves them: a first
    /// download, older history added below, a fork, one below the lowest header.
    /// Filters are never there without headers. Should a later dash-spv store
    /// them otherwise, [`only_filters_are_left`] would delete good data.
    #[tokio::test]
    async fn dash_spv_never_stores_filters_without_headers() {
        use dash_spv::ClientConfig;
        use dash_spv::test_utils::{
            BlockHeaderStorage, DiskStorageManager, FilterStorage, StorageManager,
        };
        use dash_spv::types::HashedBlockHeader;
        let dir = tempfile::tempdir().unwrap();
        let config = ClientConfig::regtest().with_storage_path(dir.path().join(SPV_DIR));
        let mut store = DiskStorageManager::new(&config).await.unwrap();
        let header =
            dashcore::blockdata::constants::genesis_block(dashcore::Network::Regtest).header;
        let headers = |count: u32| {
            (0..count)
                .map(|nonce| HashedBlockHeader::from(dashcore::block::Header { nonce, ..header }))
                .collect::<Vec<_>>()
        };
        let left = || only_filters_are_left(dir.path()).unwrap();
        store
            .store_headers_at_height(&headers(5_000), 25_000)
            .await
            .unwrap();
        for height in 25_000..30_000 {
            store.store_filter(height, &[1]).await.unwrap();
        }
        store.stop().await;
        assert!(!left(), "a first download");
        store
            .store_headers_at_height(&headers(15_000), 10_000)
            .await
            .unwrap();
        for height in (10_000..25_000).rev() {
            store.store_filter(height, &[1]).await.unwrap();
            assert!(!left(), "{height}");
        }
        store.stop().await;
        StorageManager::truncate_above(&mut store, 12_000)
            .await
            .unwrap();
        assert!(!left(), "a fork");
        store.stop().await;
        assert!(!left() && !numbers(dir.path()).is_empty());
        StorageManager::truncate_above(&mut store, 5_000)
            .await
            .unwrap();
        assert!(
            !left() && numbers(dir.path()).is_empty(),
            "a fork below them all"
        );
    }

    #[test]
    fn a_missing_filter_file_is_told_from_its_neighbours_names() {
        let dir = tempfile::tempdir().unwrap();
        let missing = || a_filter_file_is_missing(dir.path()).unwrap();
        assert!(!missing(), "no folder");
        let folder = dir.path().join(SPV_DIR).join(FILTERS.folder);
        std::fs::create_dir_all(&folder).unwrap();
        assert!(!missing(), "no file");
        for number in 300..1_700 {
            std::fs::write(folder.join(format!("segment_{number:06}.dat")), b"").unwrap();
        }
        for foreign in [
            "segment_000001.dat.tmp",
            "segment_1 (2).dat",
            ".DS_Store",
            "segment_4294967295.dat",
        ] {
            std::fs::write(folder.join(foreign), b"").unwrap();
        }
        assert!(!missing());
        for number in [900, 1_200] {
            std::fs::remove_file(folder.join(format!("segment_{number:06}.dat"))).unwrap();
            assert!(missing());
        }
    }

    /// As [`write`], a header file.
    pub(crate) fn write_headers(data_dir: &Path, number: u32, stored: impl Fn(u32) -> bool) {
        let mut bytes = Vec::new();
        for place in 0..HEADERS.per_file {
            match stored(place) {
                true => bytes.extend([[0, 0, 0, 0x20].as_slice(), &[0xff; 108]].concat()),
                false => bytes
                    .extend([[0xff, 0xff, 0xff, 0x7f].as_slice(), &[0xff; 76], &[9; 32]].concat()),
            }
        }
        store(data_dir, &HEADERS, number, bytes);
    }

    #[test]
    fn the_last_saved_header_is_known_only_from_a_highest_file_that_reads() {
        let dir = tempfile::tempdir().unwrap();
        let last = |heights: &[u32]| {
            let saved = saved_headers(dir.path(), &heights.iter().copied().collect()).unwrap();
            let there: Vec<u32> = saved.hashes.keys().copied().collect();
            assert!(saved.times.keys().eq(&there));
            (saved.last, there)
        };
        assert_eq!(last(&[5]), (None, vec![]), "no folder");
        for start in [1, CHECKPOINT_HEADERS as u32] {
            write_headers(dir.path(), 0, |place| (5..5 + start).contains(&place));
            assert_eq!(
                last(&[5]),
                (None, vec![5]),
                "only the {start} it starts with"
            );
        }
        write_headers(dir.path(), 0, |_| true);
        write_headers(dir.path(), 1, |place| place < 50);
        assert_eq!(last(&[5, 10_049, 10_050]), (Some(10_049), vec![5, 10_049]));
        let file = dir.path().join("spv/block_headers/segment_000001.dat");
        let whole = std::fs::read(&file).unwrap();
        let mut damaged = whole.clone();
        damaged[49 * 112 + 80] ^= 1;
        std::fs::write(&file, damaged).unwrap();
        assert_eq!(last(&[5, 10_049]), (None, vec![5]), "a changed hash");
        std::fs::write(&file, &whole[..whole.len() - CHECKSUM]).unwrap();
        assert_eq!(last(&[10_049]), (Some(10_049), vec![10_049]), "no checksum");
        std::fs::write(&file, b"another form").unwrap();
        assert_eq!(last(&[5]), (None, vec![5]), "it does not read");
        std::fs::remove_dir_all(dir.path().join("spv/block_headers")).unwrap();
        std::fs::create_dir(dir.path().join("spv/block_headers")).unwrap();
        assert_eq!(last(&[5]), (None, vec![]), "no file");
    }

    /// The header file with the headers of `blocks`, each by its height, hash
    /// and time, and no others.
    pub(crate) fn write_headers_of(data_dir: &Path, blocks: &[(u32, BlockHash, u32)]) {
        let number = blocks[0].0 / HEADERS.per_file;
        let mut bytes = [[0xff, 0xff, 0xff, 0x7f].as_slice(), &[0xff; 76], &[9; 32]]
            .concat()
            .repeat(HEADERS.per_file as usize);
        for (height, hash, time) in blocks {
            assert_eq!(height / HEADERS.per_file, number);
            let header = &mut bytes[(height % HEADERS.per_file) as usize * 112..][..112];
            header.fill(0);
            header[68..72].copy_from_slice(&time.to_le_bytes());
            header[80..].copy_from_slice(hash.as_ref());
        }
        store(data_dir, &HEADERS, number, bytes);
    }

    /// Changes the time in the saved header at `height`.
    pub(crate) fn damage_header(data_dir: &Path, height: u32) {
        let path = path(data_dir, &HEADERS, height / HEADERS.per_file);
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[(height % HEADERS.per_file) as usize * 112 + 68] ^= 1;
        std::fs::write(path, bytes).unwrap();
    }

    /// As [`write`], a filter header file.
    pub(crate) fn write_filter_headers(data_dir: &Path, number: u32, stored: impl Fn(u32) -> bool) {
        let bytes = (0..FILTER_HEADERS.per_file).flat_map(|place| [u8::from(stored(place)); 32]);
        store(data_dir, &FILTER_HEADERS, number, bytes.collect());
    }

    fn store(data_dir: &Path, store: &Store, number: u32, mut bytes: Vec<u8>) {
        bytes.extend(blake3::hash(&bytes).as_bytes());
        let path = path(data_dir, store, number);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    fn path(data_dir: &Path, store: &Store, number: u32) -> PathBuf {
        (data_dir.join(SPV_DIR).join(store.folder)).join(format!("segment_{number:06}.dat"))
    }

    pub(crate) fn numbers(data_dir: &Path) -> Vec<u32> {
        hold(&data_dir.join(SPV_DIR).join(FILTERS.folder))
            .unwrap()
            .map_or(Vec::new(), |folder| files(&folder).unwrap())
            .into_iter()
            .map(|(number, _)| number)
            .collect()
    }

    fn look(data_dir: &Path) -> io::Result<Look> {
        Look::through(data_dir, &|_, _| Ok(()))
    }

    fn find(data_dir: &Path, store: &Store) -> Found {
        let folder = hold(&data_dir.join(SPV_DIR).join(store.folder)).unwrap();
        super::find(folder.as_ref(), store, &|_| Ok(())).unwrap()
    }

    /// The first and last heights of the gaps, all files of a known form.
    fn gaps(data_dir: &Path, store: &Store) -> Vec<(u32, u32)> {
        let found = find(data_dir, store);
        assert!(!found.unknown);
        ends(&found)
    }

    fn ends(found: &Found) -> Vec<(u32, u32)> {
        found.gaps.iter().map(|gap| (gap.first, gap.last)).collect()
    }

    fn found(files: &[(u32, std::ops::Range<u32>)]) -> Vec<(u32, u32)> {
        let dir = tempfile::tempdir().unwrap();
        for (number, stored) in files {
            write(dir.path(), *number, |place| stored.contains(&place));
        }
        gaps(dir.path(), &FILTERS)
    }

    /// A chain data file the release `version` stored, up to block 105.
    pub(crate) fn of_release(version: &str, folder: &str) -> PathBuf {
        let releases = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../testdata/upgrade");
        let spv = releases.join(version).join("data/regtest/spv");
        spv.join(folder).join("segment_000000.dat")
    }

    /// What dash-spv has not fetched yet is not missing: below the lowest
    /// stored filter, and above the highest.
    #[test]
    fn filters_still_to_come_are_not_missing() {
        for files in [
            &[][..],
            &[(3, 0..ALL)],
            &[(3, 500..ALL), (4, 0..ALL), (5, 0..1)],
            &[(3, 500..700)],
            &[(3, 500..ALL), (4, 0..0)],
            &[(3, 0..0), (4, 0..ALL)],
        ] {
            assert_eq!(found(files), [], "{files:?}");
        }
    }

    #[test]
    fn an_empty_place_below_a_stored_filter_is_found() {
        let end = found(&[(3, 0..1_500), (4, 0..10)]);
        assert_eq!(end, [(7_500, 7_999)], "the end of a file");
        let whole = [(8_000, 9_999)];
        assert_eq!(found(&[(3, 0..ALL), (4, 0..0), (5, 0..1)]), whole, "empty");
        assert_eq!(found(&[(3, 0..ALL), (5, 0..1)]), whole, "missing");
        assert_eq!(found(&[(3, 0..ALL), (4, 1..ALL)]), [(8_000, 8_000)]);
        assert_eq!(
            found(&[(1, 0..5), (2, 0..ALL), (3, 0..7), (4, 6..ALL)]),
            [(2_005, 3_999), (6_007, 8_005)],
            "each by itself"
        );
    }

    #[test]
    fn an_empty_place_below_a_stored_header_is_found() {
        let dir = tempfile::tempdir().unwrap();
        let gaps = || gaps(dir.path(), &HEADERS);
        assert_eq!(gaps(), []);
        // Anchored at a checkpoint, and still loading.
        write_headers(dir.path(), 5, |place| place >= 100);
        write_headers(dir.path(), 6, |place| place < 4_000);
        assert_eq!(gaps(), []);
        write_headers(dir.path(), 5, |place| (100..200).contains(&place));
        assert_eq!(gaps(), [(50_200, 59_999)]);
        write_headers(dir.path(), 5, |place| place >= 100);
        write_headers(dir.path(), 8, |_| true);
        assert_eq!(gaps(), [(64_000, 79_999)]);
    }

    #[test]
    fn an_empty_place_below_a_stored_filter_header_is_found() {
        let dir = tempfile::tempdir().unwrap();
        let gaps = || gaps(dir.path(), &FILTER_HEADERS);
        write_filter_headers(dir.path(), 1, |place| (100..200).contains(&place));
        assert_eq!(gaps(), []);
        write_filter_headers(dir.path(), 2, |place| place < 5);
        assert_eq!(gaps(), [(50_200, 99_999)]);
    }

    /// The files of the 0.x releases, which have no checksum.
    #[test]
    fn an_empty_place_in_the_files_of_an_older_release_is_found() {
        for (version, stored) in [("v0.1.0", 105), ("v0.2.0", 106), ("v0.3.0", 106)] {
            for kind in [&FILTERS, &HEADERS, &FILTER_HEADERS] {
                let dir = tempfile::tempdir().unwrap();
                let put = |number| {
                    let to = path(dir.path(), kind, number);
                    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
                    std::fs::copy(of_release(version, kind.folder), to).unwrap();
                };
                put(0);
                assert_eq!(gaps(dir.path(), kind), [], "{version} {}", kind.folder);
                put(1);
                let gap = (stored, kind.per_file - 1);
                assert_eq!(gaps(dir.path(), kind), [gap], "{version} {}", kind.folder);
            }
        }
    }

    /// A file of another form hides no gap elsewhere, and is none, but the
    /// look says so.
    #[test]
    fn a_file_of_another_form_counts_as_whole() {
        for bytes in [&[][..], &[0; 40], &[1; 5_000], &[0; 2_031]] {
            for kind in [&FILTERS, &HEADERS] {
                let dir = tempfile::tempdir().unwrap();
                let put = |number, stored: fn(u32) -> bool| match kind.folder {
                    "filters" => write(dir.path(), number, stored),
                    _ => write_headers(dir.path(), number, stored),
                };
                let find = || find(dir.path(), kind);
                put(0, |_| true);
                put(1, |_| true);
                put(2, |_| true);
                assert!(!find().unknown && find().gaps.is_empty());
                std::fs::write(path(dir.path(), kind, 1), bytes).unwrap();
                assert!(find().unknown && find().gaps.is_empty());
                put(0, |place| place < 5);
                assert!(find().unknown);
                assert_eq!(ends(&find()), [(5, kind.per_file - 1)]);
            }
        }
    }

    /// What dash-spv never stores: a file for heights no block has.
    #[test]
    fn a_file_beyond_the_last_height_is_passed_over() {
        let dir = tempfile::tempdir().unwrap();
        let last = u32::MAX / FILTERS.per_file;
        write(dir.path(), last - 1, |place| place != 7);
        let gap = (last - 1) * FILTERS.per_file + 7;
        for number in [last, last + 1, u32::MAX] {
            write(dir.path(), number, |_| true);
            assert_eq!(gaps(dir.path(), &FILTERS), [(gap, gap)], "{number}");
        }
    }

    /// A folder moved to another drive is looked through and cut there, only
    /// dash-spv's files in it. A link or a pipe in a file's place holds
    /// nothing: what it leads to is not read, and stays as it goes.
    #[cfg(unix)]
    #[test]
    fn a_linked_folder_is_dash_spvs_and_a_linked_file_is_not() {
        use std::os::unix::fs::symlink;
        let (dir, drive) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        for number in 0..5 {
            write(drive.path(), number, |place| number != 1 || place < 100);
        }
        let there = drive.path().join(SPV_DIR).join(FILTERS.folder);
        std::fs::write(there.join("notes.txt"), b"mine").unwrap();
        let folder = dir.path().join(SPV_DIR).join(FILTERS.folder);
        write_genesis(dir.path());
        symlink(&there, &folder).unwrap();
        assert_eq!(gaps(dir.path(), &FILTERS), [(2_100, 3_999)]);

        let elsewhere = drive.path().join("elsewhere.dat");
        std::fs::rename(there.join("segment_000003.dat"), &elsewhere).unwrap();
        symlink(&elsewhere, there.join("segment_000003.dat")).unwrap();
        let pipe = there.join("segment_000005.dat");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        let expected = [(2_100, 3_999), (6_000, 7_999), (10_000, 11_999)];
        assert_eq!(gaps(dir.path(), &FILTERS), expected);

        let whole = std::fs::read(&elsewhere).unwrap();
        look(dir.path()).unwrap().repair(dir.path()).unwrap();
        assert_eq!(numbers(dir.path()), [0]);
        assert_eq!(std::fs::read(&elsewhere).unwrap(), whole);
        assert_eq!(std::fs::read(there.join("notes.txt")).unwrap(), b"mine");
        assert_eq!(std::fs::read_link(&folder).unwrap(), there);

        std::fs::rename(&there, drive.path().join("unplugged")).unwrap();
        assert!(look(dir.path()).is_err());
        std::fs::remove_dir_all(dir.path().join(SPV_DIR)).unwrap();
        assert_eq!(gaps(dir.path(), &FILTERS), []);
        symlink(drive.path().join("gone"), dir.path().join(SPV_DIR)).unwrap();
        assert!(look(dir.path()).is_err());
    }

    /// The chain folder, or the link to it, leads elsewhere between the look
    /// and the deletion: neither place loses anything.
    #[test]
    fn only_the_folder_that_was_looked_at_is_cut() {
        for (linked, headers) in [
            (&["spv"][..], false),
            (&["spv"], true),
            (&["spv", "filters"], false),
            (&["spv", "filters"], true),
        ] {
            let (dir, drive) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            for place in ["one", "other"] {
                let place = drive.path().join(place);
                for number in 0..3 {
                    write(&place, number, |_| number != 1);
                }
                write_headers(&place, 0, |place| !headers || place != 7);
            }
            let linked = |place: &Path| linked.iter().fold(place.to_path_buf(), |p, n| p.join(n));
            let at = linked(dir.path());
            let lead_to = |place: &str| link(linked(&drive.path().join(place)), &at).unwrap();
            if !at.ends_with("spv") {
                write_headers(dir.path(), 0, |place| !headers || place != 7);
            }
            lead_to("one");
            let look = look(dir.path()).unwrap();
            unlink(&at).unwrap();
            lead_to("other");
            look.repair(dir.path()).unwrap_err();
            assert_eq!(numbers(dir.path()), [0, 1, 2], "{at:?} {headers}");
            for place in ["one", "other"] {
                assert_eq!(numbers(&drive.path().join(place)), [0, 1, 2]);
            }
        }
    }

    /// Another chain folder is there once the filters, or all chain data, are
    /// deleted: it loses nothing, but nobody has looked at it.
    #[test]
    fn a_folder_put_there_during_the_deletion_does_not_count_as_looked_at() {
        for headers in [false, true] {
            let (dir, drive) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            let place = |name: &str| drive.path().join(name);
            for name in ["one", "other"] {
                for number in 0..3 {
                    write(&place(name), number, |_| number != 1);
                }
                write_headers(&place(name), 0, |place| !headers || place != 7);
            }
            let at = dir.path().join(SPV_DIR);
            link(place("one").join(SPV_DIR), &at).unwrap();
            let other = place("other").join(SPV_DIR);
            DELETED.set(Some(Box::new(move || {
                // All chain data: the link went with it.
                if !headers {
                    unlink(&at).unwrap();
                }
                link(other, &at).unwrap();
            })));
            look(dir.path()).unwrap().repair(dir.path()).unwrap_err();
            assert_eq!(numbers(&place("one")).len(), if headers { 3 } else { 1 });
            assert_eq!(numbers(dir.path()), [0, 1, 2]);
            look(dir.path()).unwrap().repair(dir.path()).unwrap();
            assert_eq!(numbers(dir.path()).len(), usize::from(!headers));
        }

        let dir = tempfile::tempdir().unwrap();
        write_headers(dir.path(), 0, |place| place != 7);
        let spv = dir.path().join(SPV_DIR);
        DELETED.set(Some(Box::new(move || std::fs::create_dir(spv).unwrap())));
        look(dir.path()).unwrap().repair(dir.path()).unwrap();
    }

    /// Even if it leads elsewhere only once the first file is gone.
    #[cfg(unix)]
    #[test]
    fn a_cut_goes_on_in_the_folder_it_began_in() {
        let (dir, moved) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        for place in [dir.path(), moved.path()] {
            for number in 0..4 {
                write(place, number, |_| number != 1);
            }
        }
        let look = look(dir.path()).unwrap();
        let (spv, away) = (dir.path().join(SPV_DIR), dir.path().join("away"));
        std::fs::rename(&spv, &away).unwrap();
        std::fs::rename(moved.path().join(SPV_DIR), &spv).unwrap();
        let folder = look.folders[1].1.as_ref().unwrap();
        cut(dir.path(), folder, &look.filters, Some(2_000)).unwrap();
        assert_eq!(numbers(dir.path()), [0, 1, 2, 3]);
        assert_eq!(std::fs::read_dir(away.join("filters")).unwrap().count(), 1);
    }

    /// The files from the gap's up go. After each of them the look finds what
    /// is left of the same gaps, never a wider one, or none and a filter in
    /// the highest file.
    #[test]
    fn a_cut_that_ends_halfway_widens_no_gap() {
        use dw_appdb::fault::{Stage, arm};
        // Whole, only the first half, only the second, empty.
        let stored = |file: char, place: u32| match file {
            'w' => true,
            'f' => place < 1_000,
            's' => place >= 1_000,
            _ => false,
        };
        for case in ["wfwwsww", "weweesf", "wsewffe", "efefswe"] {
            let dir = tempfile::tempdir().unwrap();
            for (number, file) in (0..).zip(case.chars()) {
                write(dir.path(), number, |place| stored(file, place));
            }
            let all = gaps(dir.path(), &FILTERS);
            let mut left = numbers(dir.path()).len();
            loop {
                arm(dir.path(), "chain_gaps.cut", Stage::After);
                look(dir.path()).unwrap().repair(dir.path()).unwrap_err();
                assert_eq!(numbers(dir.path()).len(), left - 1, "one more each time");
                left -= 1;
                let now = gaps(dir.path(), &FILTERS);
                assert!(now.iter().all(|gap| all.contains(gap)), "{now:?} {all:?}");
                if now.is_empty() {
                    break;
                }
            }
            let top = *numbers(dir.path()).last().unwrap();
            assert!(find(dir.path(), &FILTERS).files.last().unwrap().filled);
            assert!(top * ALL <= all[0].0, "{top} {all:?}");
        }
    }

    #[test]
    fn a_wallet_goes_back_to_the_lowest_gap_it_was_scanned_past() {
        let gap = |first, last| Gap { first, last };
        let gaps = [gap(4_100, 5_999), gap(2_000, 2_999)];
        for (synced, birth, back) in [
            (7_000, 0, Some(1_999)),
            (3_500, 0, Some(1_999)),
            (7_000, 3_000, Some(4_099)),
            (7_000, 5_000, Some(4_999)),
            (7_000, 6_000, None),
            (1_999, 0, None),
            (4_099, 3_000, None),
            (4_100, 3_000, Some(4_099)),
            // Whole between the two, and not scanned yet.
            (4_000, 3_000, None),
            (4_999, 5_000, None),
        ] {
            assert_eq!(back_to(&gaps, synced, birth), back, "{synced} {birth}");
        }
        assert_eq!(back_to(&[gap(0, 5)], 9, 0), Some(0));
    }

    #[test]
    fn a_wallet_goes_back_over_its_last_blocks_and_no_further_than_its_birth() {
        for (synced, birth, back) in [
            (7_000, 0, Some(6_900)),
            (7_000, 6_950, Some(6_949)),
            (60, 0, Some(0)),
            (6_999, 7_000, None),
            (0, 0, None),
        ] {
            assert_eq!(over_a_fork(synced, birth), back, "{synced} {birth}");
        }
    }
}
