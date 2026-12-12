//! Command parsing and dispatch.

use std::error::Error;
use std::ffi::OsString;
use std::io;
use std::path::PathBuf;

use crate::image;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const HELP: &str = "\
ito — an adaptive, self-organizing filesystem

Usage:
    ito format <image> <size-mib>
    ito info <image>
    ito stats <image>
    ito mount <image> <mountpoint>
    ito help

Commands:
    format    Create a journaled filesystem image
    info      Display filesystem geometry
    stats     Display physical storage usage
    mount     Mount a filesystem image using FUSE
    help      Display this help message

Examples:
    ito format disk.img 64
    ito info disk.img
    ito stats disk.img
    ito mount disk.img ./mnt
";

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Format { image: PathBuf, size_mib: u64 },
    Info { image: PathBuf },
    Stats { image: PathBuf },
    Mount { image: PathBuf, mountpoint: PathBuf },
    Help,
}

impl Command {
    pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Self> {
        let mut args = args.into_iter();

        let Some(command) = args.next() else {
            return Ok(Self::Help);
        };

        let command = match command.to_str() {
            Some("format") => {
                let image = path(&mut args, "image")?;

                let size = args.next().ok_or_else(|| invalid("missing image size"))?;

                let size_mib = size
                    .to_str()
                    .and_then(|value| value.parse::<u64>().ok())
                    .filter(|&value| value > 0)
                    .ok_or_else(|| invalid("image size must be a positive integer"))?;

                Self::Format { image, size_mib }
            }
            Some("info") => Self::Info {
                image: path(&mut args, "image")?,
            },
            Some("stats") => Self::Stats {
                image: path(&mut args, "image")?,
            },
            Some("mount") => Self::Mount {
                image: path(&mut args, "image")?,
                mountpoint: path(&mut args, "mountpoint")?,
            },
            Some("help" | "--help" | "-h") => Self::Help,
            _ => {
                return Err(
                    invalid(format!("unknown command: {}", command.to_string_lossy())).into(),
                );
            }
        };

        if args.next().is_some() {
            return Err(invalid("unexpected arguments").into());
        }

        Ok(command)
    }

    pub fn execute(self) -> Result<()> {
        match self {
            Self::Format { image, size_mib } => image::format(&image, size_mib),
            Self::Info { image } => image::info(&image),
            Self::Stats { image } => image::stats(&image),
            Self::Mount { image, mountpoint } => image::mount(&image, &mountpoint),
            Self::Help => {
                print!("{HELP}");
                Ok(())
            }
        }
    }
}

fn path(args: &mut impl Iterator<Item = OsString>, name: &str) -> Result<PathBuf> {
    args.next()
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
        .ok_or_else(|| invalid(format!("missing {name}")).into())
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Command> {
        Command::parse(args.iter().map(OsString::from))
    }

    #[test]
    fn parses_format() {
        assert_eq!(
            parse(&["format", "disk.img", "64"]).unwrap(),
            Command::Format {
                image: PathBuf::from("disk.img"),
                size_mib: 64,
            }
        );
    }

    #[test]
    fn parses_info() {
        assert_eq!(
            parse(&["info", "disk.img"]).unwrap(),
            Command::Info {
                image: PathBuf::from("disk.img"),
            }
        );
    }

    #[test]
    fn parses_stats() {
        assert_eq!(
            parse(&["stats", "disk.img"]).unwrap(),
            Command::Stats {
                image: PathBuf::from("disk.img"),
            }
        );
    }

    #[test]
    fn parses_mount() {
        assert_eq!(
            parse(&["mount", "disk.img", "./mnt"]).unwrap(),
            Command::Mount {
                image: PathBuf::from("disk.img"),
                mountpoint: PathBuf::from("./mnt"),
            }
        );
    }

    #[test]
    fn defaults_to_help() {
        assert_eq!(parse(&[]).unwrap(), Command::Help);
    }

    #[test]
    fn parses_help_aliases() {
        for alias in ["help", "--help", "-h"] {
            assert_eq!(parse(&[alias]).unwrap(), Command::Help);
        }
    }

    #[test]
    fn rejects_unknown_command() {
        assert!(parse(&["unknown"]).is_err());
    }

    #[test]
    fn rejects_missing_arguments() {
        assert!(parse(&["format"]).is_err());
        assert!(parse(&["format", "disk.img"]).is_err());
        assert!(parse(&["info"]).is_err());
        assert!(parse(&["stats"]).is_err());
        assert!(parse(&["mount", "disk.img"]).is_err());
    }

    #[test]
    fn rejects_invalid_size() {
        for size in ["0", "-1", "abc", "1.5"] {
            assert!(parse(&["format", "disk.img", size]).is_err());
        }
    }

    #[test]
    fn rejects_extra_arguments() {
        assert!(parse(&["help", "extra"]).is_err());
        assert!(parse(&["info", "disk.img", "extra"]).is_err());
        assert!(parse(&["format", "disk.img", "64", "extra"]).is_err());
    }

    #[test]
    fn accepts_paths_with_spaces() {
        assert_eq!(
            parse(&["info", "my disk.img"]).unwrap(),
            Command::Info {
                image: PathBuf::from("my disk.img"),
            }
        );
    }
}
