/// Parse the command line and run one AnyFeedback verb.
fn main() {
    anyfeedback::cli::run(anyfeedback::cli::parse());
}
