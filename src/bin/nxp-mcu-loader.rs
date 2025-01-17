use anyhow::{Context as _, Result};
use clap::{Args, Parser, Subcommand};
use log::error;
use nxp_mcu_loader::device::Device;
use nxp_mcu_loader::spi::SpiTransport;
use std::process::ExitCode;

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
}

fn main() -> ExitCode {
    env_logger::init();

    if let Err(err) = run() {
        error!("{err:#}");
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
    }

    Ok(())
}
