//! La orden que enciende un servidor: cómo se arma y cómo se escribe a mano.

use crate::profile::Launch;
use crate::server::{BuildInfo, Record};
use anyhow::{Context, Result};
use std::path::Path;

/// Separa una línea en palabras; lo que va entre comillas es una sola. La
/// barra invertida no significa nada especial, porque es la de las rutas.
pub fn words(text: &str) -> Vec<String> {
    let (mut out, mut word, mut quoted, mut any) = (vec![], String::new(), false, false);
    for c in text.chars() {
        match c {
            '"' => (quoted, any) = (!quoted, true),
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut word));
                }
                any = false;
            }
            c => {
                word.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(word);
    }
    out
}

/// Lo contrario de [`words`].
pub fn line(words: &[String]) -> String {
    let quote = |w: &String| match w.is_empty() || w.contains(char::is_whitespace) {
        true => format!("\"{w}\""),
        false => w.clone(),
    };
    words.iter().map(quote).collect::<Vec<_>>().join(" ")
}

/// Cuántos megas son `8G`, `6144m` o `1073741824`.
fn megas(text: &str) -> Option<u32> {
    let text = text.trim().to_ascii_lowercase();
    let unit = |suffix: char| text.strip_suffix(suffix).and_then(|n| n.parse::<u64>().ok());
    let found = match text.chars().last()? {
        'g' => unit('g')?.checked_mul(1024)?,
        'm' => unit('m')?,
        'k' => unit('k')? / 1024,
        _ => text.parse::<u64>().ok()? >> 20,
    };
    u32::try_from(found).ok().filter(|m| *m > 0)
}

/// Aparta la memoria, que tiene su propio ajuste, del resto de opciones.
pub fn split_memory(options: Vec<String>) -> (Option<u32>, Vec<String>) {
    let mut memory = None;
    let rest = options.into_iter().filter(|o| {
        if let Some(most) = o.strip_prefix("-Xmx") {
            memory = megas(most).or(memory);
        }
        !o.starts_with("-Xmx") && !o.starts_with("-Xms")
    });
    let rest = rest.collect();
    (memory, rest)
}

/// La orden completa, con el programa delante.
pub fn build(launch: &Launch, record: &Record, info: &BuildInfo, java: &Path, temp: &Path) -> Result<Vec<String>> {
    let own = &record.advanced;
    let mut out: Vec<String> = vec![];
    for part in &launch.command {
        match part.as_str() {
            "{java}" => out.push(java.to_string_lossy().into_owned()),
            "{jvm}" => match &own.jvm {
                Some(text) => out.extend(split_memory(words(text)).1),
                None => out.extend(info.jvm.iter().cloned()),
            },
            "{start}" => match &own.start {
                Some(text) => out.extend(words(text)),
                None => out.extend(info.start.iter().cloned()),
            },
            "{args}" => out.extend(words(&own.args)),
            part => {
                let memory = record.memory.to_string();
                out.push(part.replace("{memory}", &memory).replace("{temp}", &temp.to_string_lossy()));
            }
        }
    }
    out.first().context("El perfil del juego no dice cómo arrancarlo.")?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::{Said, builtin};

    #[test]
    fn separa_y_junta_palabras() {
        for (text, expected) in [
            ("", vec![]),
            ("  -Xmx8G   -jar  x.jar ", vec!["-Xmx8G", "-jar", "x.jar"]),
            (r#""C:\Program Files\Java\bin\java.exe" -Da="b c""#, vec![r"C:\Program Files\Java\bin\java.exe", "-Da=b c"]),
            (r#"-Dvacio="" """#, vec!["-Dvacio=", ""]),
            (r#"sin "cerrar aqui"#, vec!["sin", "cerrar aqui"]),
        ] {
            assert_eq!(words(text), expected, "{text}");
            assert_eq!(words(&line(&words(text))), expected, "{text}");
        }
    }

    #[test]
    fn la_memoria_se_aparta() {
        let (memory, rest) = split_memory(words("-Xms8G -Xmx8G -XX:+UseG1GC"));
        assert_eq!((memory, rest), (Some(8192), vec!["-XX:+UseG1GC".to_string()]));
        assert_eq!(
            ["6144m", "6144M", "1073741824", "2048k", "x", "", "0"].map(megas),
            [Some(6144), Some(6144), Some(1024), Some(2), None, None, None]
        );
    }

    #[test]
    fn lo_que_decide_bonfire_se_aparta_de_la_orden() {
        let ours = &builtin().unwrap()[0].launch.ours;
        let part = |text: &str| ours.part(words(text));
        let (rest, said) = part("--world=../fuera -p 25570 --nojline -W D:/mundos --host --forceUpgrade");
        assert_eq!(rest, ["--nojline", "--forceUpgrade"]);
        assert_eq!(said.words, ["--world=../fuera", "-p", "25570", "-W", "D:/mundos", "--host"]);
        let some = |text: &str| Some(text.to_string());
        assert_eq!((said.world, said.worlds, said.port), (some("../fuera"), some("D:/mundos"), some("25570")));
        assert_eq!(part("--nojline --eraseCache"), (vec!["--nojline".into(), "--eraseCache".into()], Said::default()));
    }

    #[test]
    fn lo_del_usuario_sustituye_a_lo_recomendado() {
        let game = builtin().unwrap().remove(0);
        let info = BuildInfo {
            label: "1".into(),
            java: 21,
            jvm: vec!["-XX:+UseG1GC".into()],
            start: vec!["-jar".into(), "server.jar".into()],
        };
        let mut record = Record::new("Isla".into(), "minecraft", "paper", "1.21.11");
        record.memory = 2048;
        let made = |r: &Record| line(&build(&game.launch, r, &info, Path::new("java"), Path::new("C:/t")).unwrap());
        let plain = made(&record);
        let start = "java -Xms512M -Xmx2048M -Djdk.net.unixdomain.tmpdir=C:/t -XX:+UseG1GC ";
        assert!(plain.starts_with(start) && plain.ends_with(" -jar server.jar nogui"), "{plain}");
        record.advanced.jvm = Some("-Xmx9G -XX:+UseZGC".into());
        record.advanced.start = Some("@libraries/a/win_args.txt".into());
        record.advanced.args = "--pidFile \"mi archivo\"".into();
        let own = made(&record);
        assert!(
            own.contains(" -Xmx2048M ") && own.contains("=C:/t -XX:+UseZGC ") && !own.contains("G1GC") && !own.contains("9G"),
            "{own}"
        );
        assert!(own.ends_with(" @libraries/a/win_args.txt nogui --pidFile \"mi archivo\""), "{own}");
    }
}
