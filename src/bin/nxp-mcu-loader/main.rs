mod util;

use crate::util::parse_int;
use anyhow::{anyhow, bail, Context as _, Result};
use clap::{CommandFactory, Parser, Subcommand, ValueEnum};
use nxp_mcu_loader::device::{Device, PropertyTag, Transport};
use nxp_mcu_loader::plain_image::PlainImage;
use nxp_mcu_loader::spi::SpiTransport;
use nxp_mcu_loader::uart::UartTransport;
use std::io::{self, Read, Write};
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
#[command()]
struct Cli {
    /// The type of transport / interface to use.
    #[arg(
        long("transport"),
        short('t'),
        value_name = "TYPE",
        ignore_case = true,
        value_enum
    )]
    transport_type: TransportType,

    /// The device path to use, e.g.
    ///   -t uart -d /dev/ttyS0
    ///   -t spi  -d /dev/spidev0.0
    #[arg(long("device"), short('d'), value_name = "PATH", verbatim_doc_comment)]
    device: std::path::PathBuf,

    /// The speed at which the transport should run:
    ///   UART baud rate
    ///   SPI clock frequency (Hz)
    #[arg(long, short, verbatim_doc_comment)]
    speed: Option<u32>,

    /// Optional IRQn pin connection, e.g.: "/dev/gpiochip0,13:PIO0_7"
    ///   Only valid with -t spi
    #[arg(long, short, verbatim_doc_comment)]
    irq_pin: Option<GpioConnection>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Pings the MCU
    Ping,

    /// Gets the value(s) of a property
    GetProperty {
        /// The property to get
        #[arg(value_parser = clap_enum_variants!(PropertyTag))]
        prop: PropertyTag,
    },

    /// Reads memory to a file or stdout.
    ReadMemory {
        /// The address from which to read.
        #[arg(short, long, value_parser = parse_int::<u32>)]
        address: u32,

        /// The number of bytes to read.
        #[arg(short, long, value_parser = parse_int::<u32>)]
        count: u32,

        /// Memory ID. Defaults to internal memory.
        #[arg(short, long)]
        memory_id: Option<u32>,

        /// Output file to which data is written. Use '-' for stdout.
        #[arg(short('o'), long("output"), value_name = "PATH")]
        path: String,
    },

    /// Writes memory from a file or stdin.
    WriteMemory {
        /// The address at which to write.
        #[arg(short, long, value_parser = parse_int::<u32>)]
        address: u32,

        /// Memory ID. Defaults to internal memory.
        #[arg(short, long)]
        memory_id: Option<u32>,

        /// Input file from which data is read. Use '-' for stdin.
        #[arg(short('i'), long("input"), value_name = "PATH")]
        path: String,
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

    /// Configures a memory device using a preprogrammed configuration block.
    ConfigureMemory {
        /// Memory ID to configure
        #[arg(short, long, value_parser = parse_int::<u32>)]
        memory_id: u32,

        /// Configuration block (FCB) address
        #[arg(short, long, value_parser = parse_int::<u32>)]
        config_address: u32,
    },

    /// Erases a region of flash memory.
    FlashEraseRegion {
        /// Starting address of region to erase.
        #[arg(short, long, value_parser = parse_int::<u32>)]
        address: u32,

        /// The number of bytes to erase.
        #[arg(short, long, value_parser = parse_int::<u32>)]
        count: u32,

        /// Memory ID. Not required for memory-mapped regions.
        #[arg(short, long)]
        memory_id: Option<u32>,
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

fn parse_args() -> Cli {
    let args = Cli::parse();

    if args.irq_pin.is_some() && !args.transport_type.supports_irq_pin() {
        let mut cmd = Cli::command();
        cmd.error(
            clap::error::ErrorKind::ArgumentConflict,
            format!(
                "--irq-pin is not usable with --transport {:?}",
                args.transport_type
            ),
        )
        .exit();
    }

    args
}

fn run() -> Result<()> {
    let args = parse_args();

    let transport: Box<dyn Transport> = match args.transport_type {
        TransportType::Spi => {
            Box::new(SpiTransport::new(args.device, args.speed).context("Initializing spidev")?)
        }
        TransportType::Uart => {
            Box::new(UartTransport::new(args.device, args.speed).context("Initializing uart")?)
        }
    };

    let mut device = Device::new(transport);

    device.init().context("Device init")?;

    if let Some(irq_pin) = args.irq_pin {
        log::info!("Configuring IRQ pin: {}", irq_pin);

        // Open the GPIO chip and get the line.
        let mut chip = gpio_cdev::Chip::new(irq_pin.local.dev_path)?;
        let irq_line = chip.get_line(irq_pin.local.line_num)?;

        device
            .setup_irqn(irq_pin.mcu.port, irq_pin.mcu.pin, &irq_line)
            .context("Configuring IRQ line")?
    }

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
        Commands::ReadMemory {
            address,
            count,
            memory_id,
            path,
        } => {
            let mut output_file: Box<dyn Write> = match path.as_str() {
                "-" => Box::new(io::stdout()),
                path => Box::new(
                    std::fs::File::create(path)
                        .with_context(|| format!("Failed to open output file: {path}"))?,
                ),
            };

            log::info!("Reading memory: {count} bytes @ 0x{address:08X} (ID: {memory_id:?})...");
            let start_time = Instant::now();
            let result = device.read_memory(address, count, memory_id)?;
            let duration = start_time.elapsed();
            log::info!(
                "Read memory: {} bytes in {:?} ({} B/s)",
                count,
                duration,
                (count as f32) / duration.as_secs_f32(),
            );

            output_file.write_all(&result)?;
        }
        Commands::WriteMemory {
            address,
            memory_id,
            path,
        } => {
            // Read the input file
            let mut input_file: Box<dyn Read> = match path.as_str() {
                "-" => Box::new(io::stdin()),
                path => Box::new(
                    std::fs::File::open(path)
                        .with_context(|| format!("Failed to open input file: {path}"))?,
                ),
            };
            let mut data: Vec<u8> = vec![];
            input_file.read_to_end(&mut data)?;
            let count = data.len();

            // Write the data
            log::info!("Writing memory: {count} bytes @ 0x{address:08X} (ID: {memory_id:?})...");
            let start_time = Instant::now();
            device.write_memory(&data, address, memory_id)?;
            let duration = start_time.elapsed();
            log::info!(
                "Wrote memory: {} bytes in {:?} ({} B/s)",
                count,
                duration,
                (count as f32) / duration.as_secs_f32(),
            );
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
        Commands::ConfigureMemory {
            memory_id,
            config_address,
        } => {
            device.configure_memory(memory_id, config_address)?;
        }
        Commands::FlashEraseRegion {
            address,
            count,
            memory_id,
        } => {
            device.flash_erase_region(address, count, memory_id)?;
        }
    }

    Ok(())
}

////////////////////////////////////////////////////////////////////////////////////////////////////
// CLI Types

/// The type of transport (interface) to use to talk to the MCU.
#[derive(ValueEnum, Clone, Copy, Debug)]
enum TransportType {
    Spi,
    Uart,
}

impl TransportType {
    fn supports_irq_pin(self) -> bool {
        match self {
            TransportType::Spi => true,
            TransportType::Uart => false,
        }
    }
}

/// A mapping between a GPIO chip + line on the local machine, and a GPIO port + pin on the MCU.
#[derive(Clone, Debug)]
struct GpioConnection {
    local: GpioLine,
    mcu: McuPin,
}

impl std::str::FromStr for GpioConnection {
    type Err = anyhow::Error;

    // Format: <GpioLine>:<McuPin>
    // Example: "/dev/gpiochip0,13:PIO0_7"
    fn from_str(s: &str) -> Result<Self> {
        // Split on :
        let (gpio_line_str, mcu_pin_str) =
            s.split_once(':').ok_or(anyhow!("Missing ':' separator"))?;

        Ok(GpioConnection {
            local: GpioLine::from_str(gpio_line_str)?,
            mcu: McuPin::from_str(mcu_pin_str)?,
        })
    }
}

impl std::fmt::Display for GpioConnection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} -> {}", self.mcu, self.local)
    }
}

// McuPin

/// A specific GPIO port + pin on the MCU.
#[derive(Clone, Debug)]
struct McuPin {
    port: u8,
    pin: u8,
}

impl std::str::FromStr for McuPin {
    type Err = anyhow::Error;

    // Format: [PIO]x[.,_]y
    // Equivalent examples: "0.18", "0_18", "PIO0_18"
    fn from_str(mut s: &str) -> Result<Self> {
        // Remove optional "PIO" prefix
        s = s.strip_prefix("PIO").unwrap_or(s);

        // Split on any of the allowed delimiters
        let (port_str, pin_str) = s
            .split_once(['.', '_'])
            .ok_or(anyhow!("Missing separator"))?;

        Ok(McuPin {
            port: port_str
                .parse()
                .map_err(|_| anyhow!("Failed to parse port: \"{port_str}\""))?,
            pin: pin_str
                .parse()
                .map_err(|_| anyhow!("Failed to parse pin: \"{pin_str}\""))?,
        })
    }
}

impl std::fmt::Display for McuPin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PIO{}_{}", self.port, self.pin)
    }
}

// GpioLine

/// A local GPIO line, identified by a /dev/gpiochip* path and a line number.
#[derive(Clone, Debug)]
struct GpioLine {
    dev_path: std::path::PathBuf,
    line_num: u32,
}

impl std::str::FromStr for GpioLine {
    type Err = anyhow::Error;

    // Format: <device-path>,<line-number>
    // Example: /dev/gpiochip0,13
    fn from_str(s: &str) -> Result<Self> {
        // Split on ,
        let (dev_path, line_str) = s.split_once(',').ok_or(anyhow!("Missing ',' separator"))?;

        Ok(GpioLine {
            dev_path: dev_path.into(),
            line_num: line_str
                .parse()
                .map_err(|_| anyhow!("Failed to parse line number: \"{line_str}\""))?,
        })
    }
}

impl std::fmt::Display for GpioLine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{},{}", self.dev_path.display(), self.line_num)
    }
}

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

    // McuPin

    #[test]
    fn pin_from_str_missing_sep() -> Result<()> {
        let error = McuPin::from_str("12").unwrap_err();
        assert_eq!(error.root_cause().to_string(), "Missing separator");
        Ok(())
    }

    #[test]
    fn pin_from_str_period() -> Result<()> {
        let pin = McuPin::from_str("1.2")?;
        assert_eq!(pin.port, 1);
        assert_eq!(pin.pin, 2);
        Ok(())
    }

    #[test]
    fn pin_from_str_underscore() -> Result<()> {
        let pin = McuPin::from_str("1_2")?;
        assert_eq!(pin.port, 1);
        assert_eq!(pin.pin, 2);
        Ok(())
    }

    #[test]
    fn pin_from_str_pio_underscore() -> Result<()> {
        let pin = McuPin::from_str("PIO1_2")?;
        assert_eq!(pin.port, 1);
        assert_eq!(pin.pin, 2);
        Ok(())
    }

    // GpioLine

    #[test]
    fn gpio_line_from_str_missing_sep() -> Result<()> {
        let error = GpioLine::from_str("/dev/foo").unwrap_err();
        assert_eq!(error.root_cause().to_string(), "Missing ',' separator");
        Ok(())
    }

    #[test]
    fn gpio_line_from_str() -> Result<()> {
        let line = GpioLine::from_str("/dev/gpiochip0,13")?;
        assert_eq!(line.dev_path, std::path::Path::new("/dev/gpiochip0"));
        assert_eq!(line.line_num, 13);
        Ok(())
    }

    // GpioConnection

    #[test]
    fn gpio_connectionfrom_str_missing_sep() -> Result<()> {
        let error = GpioConnection::from_str("/dev/gpiochip0,13,PIO_7").unwrap_err();
        assert_eq!(error.root_cause().to_string(), "Missing ':' separator");
        Ok(())
    }

    #[test]
    fn gpio_connection_from_str() -> Result<()> {
        let conn = GpioConnection::from_str("/dev/gpiochip0,13:PIO0_7")?;
        assert_eq!(conn.local.dev_path, std::path::Path::new("/dev/gpiochip0"));
        assert_eq!(conn.local.line_num, 13);
        assert_eq!(conn.mcu.port, 0);
        assert_eq!(conn.mcu.pin, 7);
        Ok(())
    }
}
