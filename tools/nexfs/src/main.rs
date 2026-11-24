//! `nexfs` — host tool for NexFS images.
//!   nexfs mkfs <img> [size-mib]      create + format a (sparse) image
//!   nexfs ls <img>                   list files
//!   nexfs put <img> <host-file> [name]
//!   nexfs get <img> <name> <out>
//!   nexfs cat <img> <name>
//!   nexfs rm <img> <name>
//!   nexfs fsck <img>
use nexfs::{Block, BlockDevice, Error, NexFs, BS};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::process::ExitCode;

struct FileDev {
    f: File,
    blocks: u64,
}
impl BlockDevice for FileDev {
    fn block_count(&self) -> u64 {
        self.blocks
    }
    fn read_block(&mut self, n: u64, buf: &mut Block) -> Result<(), Error> {
        self.f.seek(SeekFrom::Start(n * BS as u64)).map_err(|_| Error::Io)?;
        self.f.read_exact(buf).map_err(|_| Error::Io)
    }
    fn write_block(&mut self, n: u64, buf: &Block) -> Result<(), Error> {
        self.f.seek(SeekFrom::Start(n * BS as u64)).map_err(|_| Error::Io)?;
        self.f.write_all(buf).map_err(|_| Error::Io)
    }
}

fn open(path: &str) -> Result<FileDev, String> {
    let f = OpenOptions::new().read(true).write(true).open(path).map_err(|e| format!("{}: {}", path, e))?;
    let blocks = f.metadata().map_err(|e| e.to_string())?.len() / BS as u64;
    Ok(FileDev { f, blocks })
}

fn mount(path: &str) -> Result<NexFs<FileDev>, String> {
    NexFs::mount(open(path)?).map_err(|e| e.to_string())
}

fn run(args: &[String]) -> Result<(), String> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        ["mkfs", img, rest @ ..] => {
            let mib: u64 = rest.first().map_or(Ok(64), |s| s.parse()).map_err(|_| "size must be a number of MiB")?;
            let f = File::create(img).map_err(|e| e.to_string())?;
            f.set_len(mib << 20).map_err(|e| e.to_string())?;
            drop(f);
            NexFs::format(open(img)?, "nexbitra").map_err(|e| e.to_string())?;
            println!("formatted {} ({} MiB)", img, mib);
        }
        ["ls", img] => {
            let fs = mount(img)?;
            for i in fs.list() {
                println!("{:<32} {:>9} bytes  sha256:{}", i.name, i.size, nexpkg_hex(&i.sha));
            }
            let s = fs.stats();
            println!("{} file(s), {}/{} data blocks used, {} healed at mount", s.files, s.used_blocks, s.data_blocks, s.healed);
        }
        ["put", img, file, rest @ ..] => {
            let name = rest.first().copied().map(String::from).unwrap_or_else(|| std::path::Path::new(file).file_name().unwrap().to_string_lossy().into_owned());
            let data = std::fs::read(file).map_err(|e| format!("{}: {}", file, e))?;
            mount(img)?.write(&name, &data, 0).map_err(|e| e.to_string())?;
            println!("put {} ({} bytes)", name, data.len());
        }
        ["get", img, name, out] => {
            let d = mount(img)?.read(name).map_err(|e| e.to_string())?;
            std::fs::write(out, d).map_err(|e| e.to_string())?;
        }
        ["cat", img, name] => {
            let d = mount(img)?.read(name).map_err(|e| e.to_string())?;
            std::io::stdout().write_all(&d).map_err(|e| e.to_string())?;
        }
        ["rm", img, name] => mount(img)?.remove(name).map_err(|e| e.to_string())?,
        ["fsck", img] => {
            let r = mount(img)?.fsck().map_err(|e| e.to_string())?;
            println!("{} file(s) checked", r.files);
            for n in &r.bad_hash {
                println!("DAMAGED: {}", n);
            }
            if !r.is_clean() {
                return Err("filesystem has errors".into());
            }
            println!("clean");
        }
        _ => return Err("usage: nexfs mkfs|ls|put|get|cat|rm|fsck <img> ...".into()),
    }
    Ok(())
}

fn nexpkg_hex(b: &[u8]) -> String {
    b.iter().take(8).map(|x| format!("{:02x}", x)).collect()
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("nexfs: {}", e);
            ExitCode::FAILURE
        }
    }
}
