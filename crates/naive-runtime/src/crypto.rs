//! What a plugin needs to make a secret and to prove that it knows one.
//! Lua has neither a source of unpredictable bytes nor a hash that is
//! practical to write by hand.
use mlua::{Lua, Result, Table};
use sha2::{Digest, Sha256};

/// More than this in one call is a mistake, not a secret.
const MOST: usize = 4096;

pub fn api(lua: &Lua) -> Result<Table> {
    let crypto = lua.create_table()?;
    crypto.set(
        "random",
        lua.create_function(|lua, count: usize| {
            if count == 0 || count > MOST {
                return Err(mlua::Error::runtime(format!(
                    "expected a count of bytes from 1 to {MOST}"
                )));
            }
            let mut bytes = vec![0; count];
            // The system's generator, which no other program can predict.
            getrandom::fill(&mut bytes).map_err(mlua::Error::external)?;
            lua.create_string(&bytes)
        })?,
    )?;
    crypto.set(
        "sha256",
        lua.create_function(|lua, data: mlua::LuaString| {
            lua.create_string(Sha256::digest(data.as_bytes()))
        })?,
    )?;
    Ok(crypto)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_strings_survive_the_lua_boundary() {
        let lua = Lua::new();
        let crypto = api(&lua).unwrap();
        let random: mlua::Function = crypto.get("random").unwrap();
        assert!(random.call::<mlua::LuaString>(0).is_err());
        assert!(random.call::<mlua::LuaString>(MOST + 1).is_err());
        let bytes = random.call::<mlua::LuaString>(MOST).unwrap();
        assert_eq!(bytes.as_bytes().len(), MOST);
        let hash: mlua::Function = crypto.get("sha256").unwrap();
        let data = b"\x00\xffa";
        let actual = hash
            .call::<mlua::LuaString>(lua.create_string(data).unwrap())
            .unwrap();
        assert_eq!(&*actual.as_bytes(), &Sha256::digest(data)[..]);
    }
}
