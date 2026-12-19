//! One-off helper: embed an .ico as the main application icon of a PE (.exe), with no resource
//! compiler needed. Usage: icontool <exe> <ico>

use editpe::Image;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 3 {
        eprintln!("usage: icontool <exe> <ico>");
        std::process::exit(2);
    }
    let (exe, ico) = (&args[1], &args[2]);
    let mut image = Image::parse_file(exe)?;
    let mut resources = image.resource_directory().cloned().unwrap_or_default();
    resources.set_main_icon_file(ico)?;
    image.set_resource_directory(resources)?;
    image.write_file(exe)?;
    println!("embedded {ico} into {exe}");
    Ok(())
}
