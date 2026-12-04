use std::collections::BTreeMap;

pub const SLOTS: usize = 4;
pub type Values = [i32; SLOTS];
pub type Overrides = BTreeMap<String, i32>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Integer { min: i32, max: i32 },
    Toggle,
    Choice(Vec<String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parameter {
    pub id: String,
    pub label: String,
    pub kind: Kind,
    pub default: i32,
}

impl Parameter {
    pub fn add(parameters: &mut Vec<Self>, id: &str, value: &str) -> Result<(), String> {
        let error = || format!("Invalid parameter {id}.");
        if parameters.len() == SLOTS
            || id.is_empty()
            || !id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
            || parameters.iter().any(|param| param.id == id)
        {
            return Err(error());
        }
        let fields: Vec<_> = value.split('|').map(str::trim).collect();
        let number = |text: &str| text.parse::<i32>().map_err(|_| error());
        let (label, kind, default) = match fields.as_slice() {
            [label, "int", min, max, default] => (
                *label,
                Kind::Integer {
                    min: number(min)?,
                    max: number(max)?,
                },
                number(default)?,
            ),
            [label, "bool", default] => (
                *label,
                Kind::Toggle,
                i32::from(default.parse::<bool>().map_err(|_| error())?),
            ),
            [label, "choice", choices, default] => {
                let choices: Vec<_> = choices.split(',').map(|s| s.trim().to_owned()).collect();
                if choices.len() < 2
                    || choices
                        .iter()
                        .any(|item| item.is_empty() || item.contains('\0'))
                {
                    return Err(error());
                }
                (*label, Kind::Choice(choices), number(default)?)
            }
            _ => return Err(error()),
        };
        let parameter = Self {
            id: id.into(),
            label: label.into(),
            kind,
            default,
        };
        if label.is_empty() || label.contains('\0') || !parameter.accepts(default) {
            return Err(error());
        }
        parameters.push(parameter);
        Ok(())
    }

    fn accepts(&self, value: i32) -> bool {
        match &self.kind {
            Kind::Integer { min, max } => (*min..=*max).contains(&value),
            Kind::Toggle => (0..=1).contains(&value),
            Kind::Choice(values) => (0..values.len() as i32).contains(&value),
        }
    }
}

pub fn resolve(parameters: &[Parameter], saved: Option<&Overrides>) -> Values {
    let mut values = [0; SLOTS];
    for (slot, parameter) in values.iter_mut().zip(parameters) {
        *slot = saved
            .and_then(|saved| saved.get(&parameter.id))
            .copied()
            .filter(|&value| parameter.accepts(value))
            .unwrap_or(parameter.default);
    }
    values
}

pub fn overrides(parameters: &[Parameter], values: Values) -> Overrides {
    parameters
        .iter()
        .zip(values)
        .map(|(parameter, value)| (parameter.id.clone(), value))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_order_controls_shader_slots_and_ids_keep_saved_values() {
        let mut parameters = Vec::new();
        Parameter::add(&mut parameters, "format", "Format|choice|24-hour,12-hour|0").unwrap();
        Parameter::add(&mut parameters, "seconds", "Show seconds|bool|true").unwrap();
        Parameter::add(&mut parameters, "size", "Size|int|25|300|100").unwrap();
        assert!(Parameter::add(&mut parameters, "size", "Size again|int|0|3|0").is_err());
        let saved = Overrides::from([("format".into(), 1), ("size".into(), 400)]);
        assert_eq!(resolve(&parameters, Some(&saved)), [1, 1, 100, 0]);
        parameters.reverse();
        assert_eq!(resolve(&parameters, Some(&saved)), [100, 1, 1, 0]);
    }
}
