//! Against a real kernel collection. `RADEON_KC` names the file; it is Apple's and not in this folder.
use radeon::{chips, collection::Collection, survey::{self, Row, State}};

fn real(check: impl FnOnce(&Collection)) {
    let Some(file) = std::env::var_os("RADEON_KC") else {
        eprintln!("RADEON_KC is not set: nothing was checked");
        return;
    };
    let bytes = std::fs::read(file).unwrap();
    check(&Collection::read(&bytes).unwrap());
}

/// Cards that work with Apple's driver must come out as working. Else the tool looks in the wrong places.
#[test]
fn cards_that_work_are_ready() {
    real(|all| {
        for number in [21, 23] {
            let parts = survey::survey(all, chips::chip(number).unwrap()).unwrap();
            let not: Vec<_> = parts.iter().filter(|part| part.state != State::Ready).collect();
            assert!(not.is_empty(), "Navi {number}: {not:?}");
        }
    });
}

/// Apple's own rows for Navi 21 and 23 carry the revision numbers of AMD's Linux driver, so those for Navi 22 can too.
#[test]
fn apple_counts_revisions_as_linux_does() {
    real(|all| {
        let library = survey::library(all, 23).unwrap().kext;
        for number in [21, 23] {
            let chip = chips::chip(number).unwrap();
            let rows: Vec<_> = survey::capabilities(&library, chip).into_iter().filter(|(_, set)| set.contains(&format!("NAVI{number}"))).collect();
            assert!(!rows.is_empty());
            for (row, _) in rows {
                assert_eq!(row.external_revision, chip.external_revision + row.revision, "{row:x?}");
            }
        }
    });
}

#[test]
fn apple_lists_the_rx_6700_but_gives_it_nothing() {
    real(|all| {
        let (chip, library) = (chips::chip(22).unwrap(), survey::library(all, 23).unwrap().kext);
        let known = survey::devices(&library, chip);
        assert!(known.iter().any(|(device, _)| *device == 0x73df));
        assert!(survey::capabilities(&library, chip).is_empty());
        assert_eq!(survey::missing_rows(chip, &known).len(), known.len());
    });
}

#[test]
fn a_row_is_written_as_it_is_read() {
    let row = Row { family: 0x8f, device: 0x73df, revision: 0, external_revision: 0x32, pci_revision: u32::MAX };
    assert_eq!(Row::read(&row.write()), Some(row));
}

#[test]
fn nonsense_is_no_collection() {
    assert!(Collection::read(&[]).is_none());
    assert!(Collection::read(&[0xff; 4096]).is_none());
    let mut cut = vec![0; 64];
    cut[..4].copy_from_slice(&0xfeed_facf_u32.to_le_bytes());
    cut[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(Collection::read(&cut).is_none());
}
