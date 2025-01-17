use anyhow::{Context as _, Result};
use clap::{Args, Parser, Subcommand};
use nxp_mcu_loader::device::{Device, PropertyTag};
use nxp_mcu_loader::spi::SpiTransport;
use std::process::ExitCode;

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
    }

    Ok(())
}
