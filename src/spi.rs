use crate::transport::Transport;
use spidev::{SpiModeFlags, Spidev, SpidevOptions};
use std::io;
use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};

const GPIO_CONSUMER_LABEL: &str = "nxp_mcu_loader";

pub const DEFAULT_SPEED_HZ: u32 = 1_000_000; // 1 MHz

// RT500RM 18.7.2.9.1 SPI In-System Programming - Introduction
// "The application processor (namely, host) can use the feature nIRQ pin to improve the
// communication performance between it and the boot ROM, which can be enabled by the SetProperty
// <nIRQ pin tag> <nIRQ pin> command.
//
// Once being enabled, the host waits until it catches a negative edge on the nIRQ pin before
// reading any data from the boot ROM, and it also needs to suspend until the nIRQ pin is HIGH
// before sending any commands/data to the boot ROM."
//
// Note that this is documented on the SPI interface, but it also applies to I2C.

pub struct SpiTransport {
    spi: Spidev,
    irq_line: Option<gpio_cdev::LineHandle>,
}

impl Transport for SpiTransport {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<()> {
        self.wait_for_read()?;

        let n = self.spi.read(buf)?;
        if n != buf.len() {
            // This should never happen.
            return Err(io::Error::other(format!(
                "spidev short read: {} != {}",
                n,
                buf.len()
            )));
        }
        Ok(())
    }

    fn write(&mut self, buf: &[u8]) -> io::Result<()> {
        self.wait_for_write()?;

        let n = self.spi.write(buf)?;
        if n != buf.len() {
            // This should never happen.
            return Err(io::Error::other(format!(
                "spidev short write: {} != {}",
                n,
                buf.len()
            )));
        }
        Ok(())
    }

    fn is_polling(&self) -> bool {
        // If we are not using the IRQn feature, then we are using polling mode.
        self.irq_line.is_none()
    }
}

impl SpiTransport {
    pub fn new(path: impl AsRef<Path>, max_speed_hz: Option<u32>) -> io::Result<Self> {
        let max_speed_hz = max_speed_hz.unwrap_or(DEFAULT_SPEED_HZ);

        log::info!("Opening {} @ {} Hz", path.as_ref().display(), max_speed_hz);
        let mut spi = Spidev::open(path)?;

        //  RT500RM 18.7.2.9.1 Introduction
        // "needs to be configured to Mode 3 and 8 data bits mode"
        let options = SpidevOptions::new()
            .bits_per_word(8)
            .max_speed_hz(max_speed_hz)
            .mode(SpiModeFlags::SPI_MODE_3)
            .build();
        spi.configure(&options)?;

        Ok(Self {
            spi,
            irq_line: None,
        })
    }

    pub fn set_irq_line(&mut self, line: &gpio_cdev::Line) -> io::Result<()> {
        // TODO: Change to line.events(..., EventRequestFlags::BOTH_EDGES, ...) and handle events,
        // taking stale events into consideration.
        let irq_line = line
            .request(gpio_cdev::LineRequestFlags::INPUT, 0, GPIO_CONSUMER_LABEL)
            .map_err(|err| {
                io::Error::new(
                    io::ErrorKind::Other,
                    format!("Error opening GPIO line event handle: {}", err),
                )
            })?;
        self.irq_line = Some(irq_line);
        Ok(())
    }

    fn wait_for_read(&mut self) -> io::Result<()> {
        // "the host waits until it catches a negative edge on the nIRQ pin before reading any data
        // from the boot ROM,"
        self.wait_for_irq_line(false)
    }

    fn wait_for_write(&mut self) -> io::Result<()> {
        // "...and it also needs to suspend until the nIRQ pin is HIGH before sending any
        // commands/data to the boot ROM."
        self.wait_for_irq_line(true)
    }

    // Default time to wait for IRQ line to indicate readiness to read/write.
    //
    // TODO(jrreinhart): This actually depends on the last issued command, so it should be plumbed
    // all the way up to the Device::send_command. This is also related to READ_START_ATTEMPTS,
    // which should probably be expressed as a Duration instead, and come from the same parameter.
    // For now, we just hard-code this to one second to avoid a total lock-up.
    const IRQ_WAIT_TIMEOUT: Duration = Duration::from_secs(1);

    /// Waits for the irq_line to transition to the given level (false=low; true=high).
    ///
    /// Does nothing and returns immediately if the irq line is not configured (polling mode).
    fn wait_for_irq_line(&mut self, desired_level: bool) -> io::Result<()> {
        if let Some(irq_line) = &self.irq_line {
            let start_time = Instant::now();
            loop {
                if start_time.elapsed() >= Self::IRQ_WAIT_TIMEOUT {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "Timed out waiting for IRQ line",
                    ));
                }
                let current_level: bool = irq_line
                    .get_value()
                    .map_err(|_| io::Error::other("Failed to get irq line state"))?
                    != 0;
                if current_level == desired_level {
                    break;
                }
            }
        }
        Ok(())
    }
}
