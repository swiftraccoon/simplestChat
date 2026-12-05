//! Smoke-specific names, defaults and readiness on the shared exact engine owner.

use super::{
    options::{self, Context},
    plan,
};
use crate::{container_engine as shared, process::Executor};
pub(super) use shared::{Clock, NativeClock};
use simplestchat_toolkit::tooling::{Failure, Result};
pub(super) fn failure() -> Failure {
    shared::Scope::Smoke.failure()
}
pub(super) fn line(bytes: &[u8]) -> Result<&str> {
    shared::line(bytes, shared::Scope::Smoke)
}
#[cfg(test)]
pub(super) fn endpoint(value: &str) -> Result<String> {
    shared::endpoint(value, shared::Scope::Smoke)
}
pub(super) async fn discover(context: &Context, runner: &mut impl Executor) -> Result<String> {
    shared::discover(&context.environment, runner, shared::Policy::smoke()).await
}
pub(super) struct Engine<'a, E, C> {
    pub(super) core: shared::Core<'a, E, C>,
}
impl<'a, E: Executor, C: Clock> Engine<'a, E, C> {
    pub async fn run(&mut self, command: crate::command::Command) -> Result<Vec<u8>> {
        self.core.run(command).await
    }

    pub async fn bind(endpoint: &'a str, runner: &'a mut E, clock: &'a mut C) -> Result<Self> {
        shared::Core::bind(endpoint, runner, clock, shared::Policy::smoke())
            .await
            .map(|core| Self { core })
    }
    pub async fn database_image(&mut self) -> Result<String> {
        // A settled inspect failure is not absence evidence. It only permits
        // retrying the reference's implicit pull of this one fixed digest.
        let command = plan::docker(
            self.core.endpoint,
            &[
                "image",
                "inspect",
                "--format",
                "{{.Id}}",
                plan::POSTGRES_IMAGE,
            ],
            false,
        );
        self.core.check(false).await?;
        match self.core.raw(command).await {
            Ok(output) => {
                let image = line(&output)?;
                if !options::image_id(image) {
                    return Err(failure());
                }
                return Ok(image.into());
            }
            Err(error) if error.code() == 1 && self.core.runner.cleanup_passed() => {
                self.core.runner.ready().await?;
            }
            Err(error) => return Err(error),
        }
        let mut pull = plan::docker(
            self.core.endpoint,
            &["pull", "--quiet", plan::POSTGRES_IMAGE],
            false,
        );
        // A cold pull shares the complete remaining active budget. The native
        // runner and raw() retain grace/terminal time plus the cleanup reserve.
        pull.timeout = plan::WATCHDOG;
        pull.capture = Some(4096);
        self.run(pull).await?;
        self.core.image(plan::POSTGRES_IMAGE, false).await
    }
    pub async fn delay(&mut self) -> Result<()> {
        self.core.runner.ready().await?;
        if self.core.clock.elapsed() + plan::POLL >= plan::WATCHDOG - plan::RESERVE {
            return Err(Failure::new(124, "Container smoke readiness timed out."));
        }
        self.core.clock.sleep(plan::POLL).await;
        self.core.runner.ready().await
    }
}
pub(super) struct Resource {
    pub role: plan::Role,
    pub(super) owned: shared::OwnedContainer,
}
impl Resource {
    pub fn new(role: plan::Role, token: &str, image: Option<String>) -> Self {
        Self {
            role,
            owned: shared::OwnedContainer::new(
                shared::Scope::Smoke,
                format!("simplestchat-smoke-{}-{token}", role.label()),
                plan::OWNER.into(),
                format!("{token}:{}", role.label()),
                image,
            ),
        }
    }
}
