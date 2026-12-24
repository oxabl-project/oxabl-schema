//! The fake runtime as a program: `oxabl_schema_fake_avm --df FILE -p PROGRAM`.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code =
        oxabl_schema_fake_avm::serve(&args, std::io::stdin().lock(), std::io::stdout().lock());
    std::process::exit(code);
}
