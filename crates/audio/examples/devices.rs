fn main() {
    for (name, input, output) in mc_audio::list_devices() {
        println!("{input} {output} {name}");
    }
}