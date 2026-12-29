//! A narrow adapter for the public FTS5 tokenizer API bundled with rusqlite.
//! fts5vocab returns lexemes, but cannot tokenize a query or return byte
//! offsets for excerpts. Use SQLite's own unicode61/trigram normalization.
use rusqlite::{ffi::*, functions::FunctionFlags, Connection, Error, Result};
use std::{
    ffi::c_void,
    panic::{catch_unwind, AssertUnwindSafe},
    ptr,
};

fn check(code: i32) -> Result<()> {
    if code == SQLITE_OK {
        Ok(())
    } else {
        Err(Error::SqliteFailure(rusqlite::ffi::Error::new(code), None))
    }
}

pub(super) struct Tokenizer {
    api: fts5_tokenizer,
    instance: *mut Fts5Tokenizer,
}

impl Drop for Tokenizer {
    fn drop(&mut self) {
        // SAFETY: xCreate succeeded exactly once. No tokens are retained.
        unsafe { (self.api.xDelete.unwrap())(self.instance) }
    }
}

impl Tokenizer {
    pub(super) fn new(db: &Connection, grams: bool) -> Result<Self> {
        let mut stmt = ptr::null_mut();
        let mut api: *mut fts5_api = ptr::null_mut();
        let mut methods = std::mem::MaybeUninit::uninit();
        let mut context = ptr::null_mut();
        let mut instance = ptr::null_mut();
        let name = if grams { c"trigram" } else { c"unicode61" };
        // SAFETY: FTS5's SELECT fts5(?1) API writes one pointer into 'api'.
        // Both the binding and the statement are local, with no other use
        // of the connection until finalize. Only the two bundled stateless
        // built-ins may be selected. Their instances own all tokenizer data.
        unsafe {
            check(sqlite3_prepare_v2(
                db.handle(),
                c"SELECT fts5(?1)".as_ptr(),
                -1,
                &mut stmt,
                ptr::null_mut(),
            ))?;
            let rc = sqlite3_bind_pointer(
                stmt,
                1,
                ptr::addr_of_mut!(api).cast(),
                c"fts5_api_ptr".as_ptr(),
                None,
            );
            let step = if rc == SQLITE_OK {
                sqlite3_step(stmt)
            } else {
                rc
            };
            check(sqlite3_finalize(stmt))?;
            if step != SQLITE_ROW || api.is_null() {
                return Err(Error::InvalidQuery);
            }
            check(((*api).xFindTokenizer.ok_or(Error::InvalidQuery)?)(
                api,
                name.as_ptr(),
                &mut context,
                methods.as_mut_ptr(),
            ))?;
            let methods = methods.assume_init();
            if methods.xDelete.is_none() || methods.xTokenize.is_none() {
                return Err(Error::InvalidQuery);
            }
            check((methods.xCreate.ok_or(Error::InvalidQuery)?)(
                context,
                ptr::null_mut(),
                0,
                &mut instance,
            ))?;
            Ok(Self {
                api: methods,
                instance,
            })
        }
    }

    pub(super) fn scan<F: FnMut(&[u8], usize, usize)>(
        &mut self,
        text: &str,
        mut f: F,
    ) -> Result<()> {
        unsafe extern "C" fn emit<F: FnMut(&[u8], usize, usize)>(
            context: *mut c_void,
            _: i32,
            token: *const std::ffi::c_char,
            len: i32,
            start: i32,
            end: i32,
        ) -> i32 {
            // SAFETY: xTokenize synchronously supplies the context from the
            // call below and a byte slice valid only during this callback.
            let result = catch_unwind(AssertUnwindSafe(|| unsafe {
                let f = &mut *context.cast::<F>();
                f(
                    std::slice::from_raw_parts(token.cast(), len as usize),
                    start as usize,
                    end as usize,
                )
            }));
            match result {
                Ok(()) => SQLITE_OK,
                Err(payload) => {
                    std::mem::forget(payload);
                    SQLITE_ABORT
                }
            }
        }
        // SAFETY: text and f outlive the synchronous call, and &mut self
        // prevents concurrent calls. The built-ins use the same tokenization
        // for query and document input.
        check(unsafe {
            (self.api.xTokenize.unwrap())(
                self.instance,
                ptr::addr_of_mut!(f).cast(),
                FTS5_TOKENIZE_DOCUMENT,
                text.as_ptr().cast(),
                text.len().try_into().map_err(|_| Error::InvalidQuery)?,
                Some(emit::<F>),
            )
        })
    }
}

pub(crate) fn register(db: &Connection) -> Result<()> {
    db.create_scalar_function(
        "docket_words",
        1,
        FunctionFlags::SQLITE_DETERMINISTIC | FunctionFlags::SQLITE_INNOCUOUS,
        |ctx| {
            // SAFETY: used only in this callback, never sent to another thread.
            let mut tokenizer = Tokenizer::new(&*unsafe { ctx.get_connection()? }, false)?;
            let mut n = 0i64;
            tokenizer.scan(ctx.get_raw(0).as_str()?, |_, _, _| n += 1)?;
            Ok(n)
        },
    )
}
