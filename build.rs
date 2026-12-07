fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=proto");
    tonic_prost_build::configure()
        .build_client(true)
        .build_server(true)
        .compile_protos(
            &[
                "proto/speed/socialcards/v1/social_cards.proto",
                "proto/speed/streamframes/v1/streamframes.proto",
            ],
            &["proto"],
        )?;
    Ok(())
}
