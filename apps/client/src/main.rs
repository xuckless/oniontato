#[cfg(test)]
mod action_tests;
mod app;
#[cfg(test)]
mod app_tests;
mod call;
mod conversation;
#[cfg(test)]
mod form_tests;
mod shell;
mod store;
#[cfg(test)]
mod testing;

fn main() -> Result<(), parallax::Error> {
    let logger = env_logger::Builder::from_default_env().build();
    let level = logger.filter();
    if let Err(error) = parallax::set_logger(Box::new(logger), level) {
        eprintln!("no logging: {error}");
    }
    parallax::run(app::launch)
}
