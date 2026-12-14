use std::{
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    path::PathBuf,
    sync::{Mutex, OnceLock, mpsc::Sender},
};

use anyhow::{Context, Result, ensure};
use jni::{
    Env, EnvUnowned, JavaVM,
    objects::{JObject, JString, JValue},
    refs::Global,
    sys::{JNI_FALSE, JNI_TRUE, jboolean},
};

use crate::{config, platform::DeviceInfo, worker};

static BRIDGE: OnceLock<Bridge> = OnceLock::new();
static COMMANDS: Mutex<Option<Sender<worker::Command>>> = Mutex::new(None);

struct Bridge {
    vm: JavaVM,
    owner: Global<JObject<'static>>,
    data: PathBuf,
    xray: PathBuf,
    assets: PathBuf,
    os_version: String,
    device_model: String,
}

fn bridge() -> Result<&'static Bridge> {
    BRIDGE.get().context("Forby ещё запускается")
}

pub fn data_directory() -> Result<PathBuf> {
    Ok(bridge()?.data.clone())
}

pub fn xray_paths() -> Result<(PathBuf, PathBuf)> {
    let bridge = bridge()?;
    Ok((bridge.xray.clone(), bridge.assets.clone()))
}

pub(crate) fn device_info() -> DeviceInfo {
    let bridge = BRIDGE.get();
    DeviceInfo {
        os: "Android",
        version: bridge.map(|bridge| bridge.os_version.clone()),
        model: bridge.map(|bridge| bridge.device_model.clone()),
    }
}

pub fn open_tunnel() -> Result<OwnedFd> {
    let bridge = bridge()?;
    let fd = bridge
        .vm
        .attach_current_thread_for_scope(|env| -> Result<i32> {
            let ipv4 = env.new_string(config::TUN_DNS)?;
            let ipv6 = env.new_string(config::TUN_DNS_V6)?;
            let result = env.call_method(
                bridge.owner.as_obj(),
                jni::jni_str!("openTunnel"),
                jni::jni_sig!((ipv4: JString, ipv6: JString) -> jint),
                &[JValue::Object(&ipv4), JValue::Object(&ipv6)],
            );
            if result.is_err() && env.exception_check() {
                let _ = env.exception_clear();
            }
            result
                .and_then(|value| value.i())
                .context("Android не создал VPN-интерфейс")
        })?;
    ensure!(fd >= 0, "Android не создал VPN-интерфейс");
    // Keep the inherited descriptor away from stdin, stdout and stderr.
    let tunnel = unsafe { OwnedFd::from_raw_fd(fd) };
    let inherited = unsafe { libc::fcntl(tunnel.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 3) };
    if inherited < 0 {
        return Err(std::io::Error::last_os_error())
            .context("Не удалось передать VPN-интерфейс Xray");
    }
    Ok(unsafe { OwnedFd::from_raw_fd(inherited) })
}

fn emit(event: worker::Event) -> Result<()> {
    let bridge = bridge()?;
    bridge
        .vm
        .attach_current_thread_for_scope(|env| -> Result<()> {
            let event = env.new_string(serde_json::to_string(&event)?)?;
            let result = env.call_method(
                bridge.owner.as_obj(),
                jni::jni_str!("onEvent"),
                jni::jni_sig!((event: JString) -> void),
                &[JValue::Object(&event)],
            );
            if result.is_err() && env.exception_check() {
                let _ = env.exception_clear();
            }
            result?;
            Ok(())
        })
}

fn initialize(
    env: &mut Env,
    owner: JObject,
    data: JString,
    xray: JString,
    assets: JString,
    os_version: JString,
    device_model: JString,
) -> Result<()> {
    let mut commands = COMMANDS
        .lock()
        .map_err(|_| anyhow::anyhow!("Сетевой процесс недоступен"))?;
    if commands.is_none() {
        if BRIDGE.get().is_none() {
            let setup = Bridge {
                vm: env.get_java_vm()?,
                owner: env.new_global_ref(owner)?,
                data: PathBuf::from(data.try_to_string(env)?),
                xray: PathBuf::from(xray.try_to_string(env)?),
                assets: PathBuf::from(assets.try_to_string(env)?),
                os_version: os_version.try_to_string(env)?,
                device_model: device_model.try_to_string(env)?,
            };
            BRIDGE
                .set(setup)
                .map_err(|_| anyhow::anyhow!("Forby уже запущен"))?;
        }
        *commands = Some(worker::start(crate::profiles::Store::open, |event| {
            if matches!(event, worker::Event::Exited(_))
                && let Ok(mut commands) = COMMANDS.lock()
            {
                *commands = None;
            }
            let _ = emit(event);
        }));
    }
    Ok(())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_forby_client_Bridge_nativeInit(
    mut env: EnvUnowned,
    owner: JObject,
    data: JString,
    xray: JString,
    assets: JString,
    os_version: JString,
    device_model: JString,
) -> jboolean {
    env.with_env(|env| -> jni::errors::Result<_> {
        Ok(
            if initialize(env, owner, data, xray, assets, os_version, device_model).is_ok() {
                JNI_TRUE
            } else {
                JNI_FALSE
            },
        )
    })
    .resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_forby_client_Bridge_nativeCommand(
    mut env: EnvUnowned,
    _owner: JObject,
    command: JString,
) -> jboolean {
    env.with_env(|env| -> jni::errors::Result<_> {
        let result = (|| -> Result<()> {
            let command = command.try_to_string(env)?;
            let command = serde_json::from_str(&command)?;
            COMMANDS
                .lock()
                .map_err(|_| anyhow::anyhow!("Сетевой процесс недоступен"))?
                .as_ref()
                .context("Forby ещё запускается")?
                .send(command)
                .map_err(|_| anyhow::anyhow!("Сетевой процесс остановлен"))
        })();
        Ok(if result.is_ok() { JNI_TRUE } else { JNI_FALSE })
    })
    .resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}
