use anyhow::{anyhow, bail, Context as _, Result};
use clap::{Args, Parser, Subcommand};
use nxp_mcu_loader::device::{Device, PropertyTag};
use nxp_mcu_loader::plain_image::PlainImage;
use nxp_mcu_loader::spi::SpiTransport;
use std::process::ExitCode;
use std::time::Instant;

// https://github.com/clap-rs/clap/discussions/4264
macro_rules! clap_enum_variants {
    ($e: ty) => {{
        use clap::builder::TypedValueParser;
        use strum::VariantNames;
        clap::builder::PossibleValuesParser::new(<$e>::VARIANTS).map(|s| s.parse::<$e>().unwrap())
    }};
}

#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    #[clap(flatten)]
    spi_opts: SpiOpts,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Args)]
struct SpiOpts {
    /// The SPI device to use, e.g. /dev/spidev0.0
    #[arg(long, short)]
    dev: std::path::PathBuf,

    /// The frequency (in Hz) at which the SPI clock is to run.
    #[arg(long, short, default_value_t = 10000000)]
    speed: u32,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Pings the MCU
    Ping,

    /// Gets the value(s) of a property
    GetProperty {
        /// The property to get
        #[arg(ignore_case=true, value_parser = clap_enum_variants!(PropertyTag))]
        prop: PropertyTag,
    },

    /// Loads and executes a plain binary firmware image
    LoadPlain {
        /// The (plain) firmware image to load and execute.
        fwimg: std::path::PathBuf,

        /// Additional data written to memory after loading but before executing the image.
        ///
        /// Format: @<addr>=<hex-data>
        /// Example: @0x1234=0011223344556677
        ///   That will write 8 bytes (0x00, 0x11, ...) starting at address 0x1234.
        ///
        /// Format: [+-]<addr>=<hex-data>
        /// Example: +0x1234=0011223344556677
        ///   That will write 8 bytes (0x00, 0x11, ...) starting at address load_addr+0x1234.
        #[arg(short, long, value_parser = clap::value_parser!(ExtraData), verbatim_doc_comment)]
        extra_data: Vec<ExtraData>,
    },
}

fn main() -> ExitCode {
    env_logger::init();

    if let Err(err) = run() {
        log::error!("{err:#}");
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn run() -> Result<()> {
    let args = Cli::parse();

    let transport =
        SpiTransport::new(args.spi_opts.dev, args.spi_opts.speed).context("Initializing spidev")?;

    let mut device = Device::new(transport);

    device.init().context("Device init")?;

    match args.command {
        Commands::Ping => {
            let result = device.ping()?;
            println!("Ping response: {}", result);
        }
        Commands::GetProperty { prop } => {
            let result = device.get_property(prop)?;
            for val in result {
                println!("{val:#x}");
            }
        }
        Commands::LoadPlain { fwimg, extra_data } => {
            log::info!("Opening firmware image: {}", fwimg.display());
            let img = PlainImage::read(fwimg)?;
            log::info!("Opened firmware image: {} bytes", img.image_length());

            // Write image to memory
            log::info!(
                "Writing image to memory: {} bytes @ 0x{:08X}...",
                img.data().len(),
                img.load_address()
            );
            let start_time = Instant::now();
            device.write_memory(img.data(), img.load_address(), None)?;
            let duration = start_time.elapsed();
            log::info!(
                "Wrote image to memory: {} bytes in {:?} ({} B/s)",
                img.data().len(),
                duration,
                (img.data().len() as f32) / duration.as_secs_f32()
            );

            // Extra data
            for extra in extra_data {
                let address = extra.location.address(img.load_address())?;
                log::info!(
                    "Writing extra data to memory: {} bytes @ 0x{:08X}...",
                    extra.data.len(),
                    address
                );
                device.write_memory(&extra.data, address, None)?;
            }

            // Execute image
            let exec_addr = img.reset_vector();
            let exec_arg = img.load_address();
            let stack_ptr = img.initial_stack_pointer();
            log::info!(
                "Executing image: PC=0x{:08X} R0=0x{:08X} SP={:08X}",
                exec_addr,
                exec_arg,
                stack_ptr
            );
            device.execute(exec_addr, exec_arg, stack_ptr)?;
            log::info!("Executed image!");
        }
    }

    Ok(())
}

////////////////////////////////////////////////////////////////////////////////////////////////////
// CLI Types

// Location

#[derive(Clone, Debug, PartialEq)]
enum Location {
    Absolute(u32),
    Relative(i32),
}

impl Location {
    pub fn address(self, base: u32) -> Result<u32> {
        match self {
            Location::Absolute(addr) => Ok(addr),
            Location::Relative(offset) => base
                .checked_add_signed(offset)
                .ok_or(anyhow!("Relative address overflowed")),
        }
    }
}

// ExtraData

#[derive(Clone, Debug)]
struct ExtraData {
    location: Location,
    data: Vec<u8>,
}

impl std::str::FromStr for ExtraData {
    type Err = anyhow::Error;

    /// Parse a string into an ExtraData.
    ///
    /// Format: @<addr>=<hex-data>
    /// Example: @0x1234=0011223344556677
    ///   That will write 8 bytes (0x00, 0x11, ...) starting at address 0x1234.
    ///
    /// Format: [+-]<addr>=<hex-data>
    /// Example: +0x1234=0011223344556677
    ///   That will write 8 bytes (0x00, 0x11, ...) starting at address load_addr+0x1234.
    fn from_str(s: &str) -> Result<Self> {
        let (addr_str, data_str) = s
            .split_once('=')
            .ok_or_else(|| anyhow!("Value missing '=' separator: '{s}'"))?;

        // Parse address
        let (prefix, addr_str) = addr_str
            .split_once("0x")
            .ok_or_else(|| anyhow!("Address missing '0x' prefix: '{addr_str}'"))?;
        let address = u32::from_str_radix(addr_str, 16)
            .map_err(|_| anyhow!("Failed to parse address: '{addr_str}'"))?;
        let location = match prefix {
            "@" => Location::Absolute(address),
            "+" | "-" => {
                let mut offset: i32 = address
                    .try_into()
                    .map_err(|_| anyhow!("Address larger than 31 bits: {address}"))?;

                if prefix == "-" {
                    offset = -offset;
                }

                Location::Relative(offset)
            }
            _ => bail!("Invalid location prefix: '{prefix}'"),
        };

        // Parse hex data
        if data_str.len() % 2 != 0 {
            bail!("Data contains an odd number of nibbles");
        }
        let data = (0..data_str.len())
            .step_by(2)
            .map(|i| &data_str[i..i + 2]) // Chunks of 2 characters
            .map(|x| u8::from_str_radix(x, 16).map_err(|_| anyhow!("Invalid hex byte: {x}")))
            .collect::<Result<Vec<u8>, _>>()?;

        Ok(ExtraData { location, data })
    }
}

////////////////////////////////////////////////////////////////////////////////////////////////////
// Tests

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr as _;
    use test_log::test;

    #[test]
    fn extra_data_from_str_empty() -> Result<()> {
        let error = ExtraData::from_str("").unwrap_err();
        assert!(error
            .root_cause()
            .to_string()
            .starts_with("Value missing '=' separator"));
        Ok(())
    }

    #[test]
    fn extra_data_from_no_eq() -> Result<()> {
        let error = ExtraData::from_str("deadbeef").unwrap_err();
        assert!(error
            .root_cause()
            .to_string()
            .starts_with("Value missing '=' separator"));
        Ok(())
    }

    #[test]
    fn extra_data_from_str_no_data() -> Result<()> {
        let result = ExtraData::from_str("@0x1234=")?;
        assert_eq!(result.location, Location::Absolute(0x1234));
        assert_eq!(result.data, &[]);
        Ok(())
    }

    #[test]
    fn extra_data_from_str_invalid_data() -> Result<()> {
        let error = ExtraData::from_str("@0x1234=aabbzz").unwrap_err();
        assert!(error
            .root_cause()
            .to_string()
            .starts_with("Invalid hex byte"));
        Ok(())
    }

    #[test]
    fn extra_data_from_str_absolute() -> Result<()> {
        let result = ExtraData::from_str("@0x1234=deadbeef")?;
        assert_eq!(result.location, Location::Absolute(0x1234));
        assert_eq!(result.data, &[0xde, 0xad, 0xbe, 0xef]);
        Ok(())
    }

    #[test]
    fn extra_data_from_str_relative_positive() -> Result<()> {
        let result = ExtraData::from_str("+0x1234=deadbeef")?;
        assert_eq!(result.location, Location::Relative(0x1234));
        assert_eq!(result.data, &[0xde, 0xad, 0xbe, 0xef]);
        Ok(())
    }

    #[test]
    fn extra_data_from_str_relative_negative() -> Result<()> {
        let result = ExtraData::from_str("-0x1234=deadbeef")?;
        assert_eq!(result.location, Location::Relative(-0x1234));
        assert_eq!(result.data, &[0xde, 0xad, 0xbe, 0xef]);
        Ok(())
    }

    #[test]
    fn location_address_relative_positive() -> Result<()> {
        let loc = Location::Relative(0x1234);
        assert_eq!(loc.address(0x80000)?, 0x81234);
        Ok(())
    }

    #[test]
    fn location_address_relative_negative() -> Result<()> {
        let loc = Location::Relative(-1);
        assert_eq!(loc.address(0x80000)?, 0x7ffff);
        Ok(())
    }
}
