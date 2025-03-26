use downcast_rs::{impl_downcast, Downcast};
use std::io;

/// Represents the transport by which a target device can be communicated with,
/// e.g. SPI, I2C, UART.
pub trait Transport: Downcast {
    /// Reads data from the target device.
    fn read(&mut self, buf: &mut [u8]) -> io::Result<()>;

    /// Writes data to the target device.
    fn write(&mut self, buf: &[u8]) -> io::Result<()>;

    /// Indicates whether this transport interface operates in "polling" mode.
    ///
    /// Returns true when the host is using an initiator-driven serial interface like SPI or I2C
    /// when _not_ using IRQn to know when data is ready.
    ///
    /// Returns false for non-polling interfaces such as UART, and SPI/I2C when used with IRQn
    /// enabled.
    ///
    /// When this is true, the upper layer must perform appropriate delays before calling read() or
    /// write().
    fn is_polling(&self) -> bool;

    fn set_irq_line(&mut self, line: &gpio_cdev::Line) -> io::Result<()> {
        let _ = line;
        Err(io::Error::new(
            io::ErrorKind::Other,
            "irq line not supported",
        ))
    }
}
impl_downcast!(Transport);
