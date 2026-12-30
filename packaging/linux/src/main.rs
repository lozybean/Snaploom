use anyhow::{Result, ensure};
use disk_core::{
    entry::FileEntry,
    filesystem::{CreateFileOptions, EditableFilesystem, Filesystem},
};
use fs_mac::hfsplus::{HfsPlusFilesystem, create_blank_hfsplus, validate_hfsplus_integrity};
use std::{fs, io::Cursor, path::Path};
type Disk<'a> = HfsPlusFilesystem<Cursor<&'a mut [u8]>>;

fn add(disk: &mut Disk, parent: &FileEntry, src: &Path) -> Result<()> {
    for d in fs::read_dir(src)? {
        let p = d?.path();
        let name = p.file_name().unwrap().to_str().unwrap();
        ensure!(!p.is_symlink());
        if p.is_dir() {
            let folder = disk.create_directory(parent, name, &Default::default())?;
            disk.set_permissions(&folder, 0o755)?;
            add(disk, &folder, &p)?;
        } else {
            let bytes = fs::read(&p)?;
            let file = disk.create_file(
                parent,
                name,
                &mut &bytes[..],
                bytes.len() as u64,
                &Default::default(),
            )?;
            disk.set_permissions(&file, if name == "Snaploom" { 0o755 } else { 0o644 })?;
        }
    }
    Ok(())
}
fn verify(disk: &mut Disk, parent: &FileEntry, src: &Path, root: bool) -> Result<()> {
    let entries = disk.list_directory(parent)?;
    ensure!(entries.len() == fs::read_dir(src)?.count() + if root { 1 } else { 0 });
    for f in &entries {
        let path = src.join(&f.name);
        println!("{} {:o}", f.path, f.mode.unwrap_or(0));
        if f.is_directory() {
            ensure!(f.mode == Some(0o40755));
            verify(disk, f, &path, false)?;
        } else if f.name == "Applications" {
            ensure!(f.mode == Some(0o120777));
            ensure!(disk.read_file(f, 128)? == b"/Applications");
        } else {
            ensure!(
                f.mode
                    == Some(if f.name == "Snaploom" {
                        0o100755
                    } else {
                        0o100644
                    })
            );
            ensure!(disk.read_file(f, 8192 * 1024)? == fs::read(path)?);
        }
    }
    Ok(())
}
fn main() -> Result<()> {
    let args = std::env::args().collect::<Vec<_>>();
    let src = Path::new(&args[1]);
    let dest = Path::new(&args[2]);
    let mut data = create_blank_hfsplus(16 * 1024 * 1024, 4096, "Snaploom", false);
    {
        let mut disk = HfsPlusFilesystem::open(Cursor::new(&mut data[..]), 0)?;
        let root = disk.root()?;
        add(&mut disk, &root, src)?;
        // TN1150 FileInfo type/creator and the BSD symlink file type.
        let options = CreateFileOptions {
            os_type: Some(*b"slnk"),
            os_creator: Some(*b"rhap"),
            ..Default::default()
        };
        let link = disk.create_file(
            &root,
            "Applications",
            &mut &b"/Applications"[..],
            13,
            &options,
        )?;
        disk.set_permissions(&link, 0o777)?;
        disk.sync_metadata()?;
    }
    // set_permissions changes only permission bits, so set the type in the catalog.
    let indices = data
        .windows(8)
        .enumerate()
        .filter(|(_, b)| *b == b"slnkrhap")
        .map(|(i, _)| i)
        .collect::<Vec<_>>();
    ensure!(indices.len() == 1);
    let i = indices[0];
    ensure!(data[i - 6..i - 4] == 0o100777u16.to_be_bytes());
    data[i - 6..i - 4].copy_from_slice(&0o120777u16.to_be_bytes());
    validate_hfsplus_integrity(&mut Cursor::new(&data), 0, &mut |msg| println!("{}", msg))?;
    let compressor = match std::env::var("SNAPLOOM_COMPRESSION").as_deref() {
        Ok("bzip2") => udif::CompressionMethod::Bzip2,
        Ok("lzfse") => udif::CompressionMethod::Lzfse,
        _ => udif::CompressionMethod::Zlib,
    };
    let mut writer = udif::create(dest)?
        .compression(compressor)
        .compression_level(9);
    writer.add_partition("Snaploom (Apple_HFS : 0)", &data)?;
    writer.finish()?;
    let mut restored = udif::DmgArchive::open(dest)?.extract_main_partition()?;
    ensure!(restored == data);
    let mut disk = HfsPlusFilesystem::open(Cursor::new(&mut restored[..]), 0)?;
    let root = disk.root()?;
    verify(&mut disk, &root, src, true)?;
    Ok(())
}
