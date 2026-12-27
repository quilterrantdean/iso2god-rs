//! Funções do Windows que a biblioteca padrão do Rust importa e o XP não tem
//! (ou tem com menos opções). São definidas aqui com os mesmos nomes, pelo que
//! o ligador usa estas em vez de as importar do `kernel32.dll`.

use core::ffi::c_void;
use core::hint;
use core::ptr;
use core::sync::atomic::{AtomicU32, Ordering};

type Handle = *mut c_void;
type Bool = i32;

const ERROR_INVALID_PARAMETER: u32 = 87;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn Sleep(milliseconds: u32);
    fn SwitchToThread() -> Bool;
    fn SetLastError(code: u32);
    fn SetFilePointerEx(file: Handle, distance: i64, position: *mut i64, method: u32) -> Bool;
    fn SetEndOfFile(file: Handle) -> Bool;
    fn FindFirstFileW(name: *const u16, data: *mut c_void) -> Handle;
}

/// Define a função e também o ponteiro `__imp__...` que o código `dllimport` usa.
macro_rules! substitute {
    ($imp:ident, $symbol:literal,
     fn $name:ident($($arg:ident: $type:ty),*) $(-> $ret:ty)? $body:block) => {
        #[unsafe(no_mangle)]
        #[allow(non_snake_case, clippy::missing_safety_doc)]
        pub unsafe extern "system" fn $name($($arg: $type),*) $(-> $ret)? $body

        #[used]
        #[unsafe(export_name = $symbol)]
        static $imp: unsafe extern "system" fn($($type),*) $(-> $ret)? = $name;
    };
}

fn backoff(spins: &mut u32) {
    match *spins {
        0..32 => hint::spin_loop(),
        32..64 => unsafe {
            SwitchToThread();
        },
        _ => unsafe { Sleep(1) },
    }
    *spins = spins.saturating_add(1);
}

/// SRWLOCK e INIT_ONCE são uma palavra do tamanho de um ponteiro, a zeros no início.
unsafe fn word<'a>(object: *mut c_void) -> &'a AtomicU32 {
    unsafe { &*object.cast::<AtomicU32>() }
}

// SRW locks (Vista). A std só os usa em modo exclusivo e quase sem disputa.

substitute! {IMP_ACQUIRE, "_imp__AcquireSRWLockExclusive@4",
    fn AcquireSRWLockExclusive(lock: *mut c_void) {
        let lock = unsafe { word(lock) };
        let mut spins = 0;
        while lock
            .compare_exchange_weak(0, 1, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            backoff(&mut spins);
        }
    }
}

substitute! {IMP_RELEASE, "_imp__ReleaseSRWLockExclusive@4",
    fn ReleaseSRWLockExclusive(lock: *mut c_void) {
        unsafe { word(lock) }.store(0, Ordering::Release);
    }
}

substitute! {IMP_TRY_ACQUIRE, "_imp__TryAcquireSRWLockExclusive@4",
    fn TryAcquireSRWLockExclusive(lock: *mut c_void) -> u8 {
        unsafe { word(lock) }
            .compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed)
            .is_ok() as u8
    }
}

// InitOnce (Vista), só no modo síncrono: 0 por iniciar, 1 em curso, 2 pronto.

substitute! {IMP_INIT_BEGIN, "_imp__InitOnceBeginInitialize@16",
    fn InitOnceBeginInitialize(
        once: *mut c_void,
        _flags: u32,
        pending: *mut Bool,
        _context: *mut *mut c_void
    ) -> Bool {
        let once = unsafe { word(once) };
        let mut spins = 0;
        loop {
            match once.compare_exchange(0, 1, Ordering::Acquire, Ordering::Acquire) {
                Ok(_) => {
                    unsafe { *pending = 1 };
                    return 1;
                }
                Err(2) => {
                    unsafe { *pending = 0 };
                    return 1;
                }
                Err(_) => backoff(&mut spins),
            }
        }
    }
}

substitute! {IMP_INIT_COMPLETE, "_imp__InitOnceComplete@12",
    fn InitOnceComplete(once: *mut c_void, flags: u32, _context: *mut c_void) -> Bool {
        const INIT_ONCE_INIT_FAILED: u32 = 4;
        let state = if flags & INIT_ONCE_INIT_FAILED != 0 { 0 } else { 2 };
        unsafe { word(once) }.store(state, Ordering::Release);
        1
    }
}

// Informação por handle (Vista). A std usa SetFileInformationByHandle para
// truncar em File::create: sem isto, reescrever um ficheiro falharia no XP.

substitute! {IMP_SET_INFO, "_imp__SetFileInformationByHandle@16",
    fn SetFileInformationByHandle(
        file: Handle,
        class: i32,
        info: *const c_void,
        size: u32
    ) -> Bool {
        const FILE_ALLOCATION_INFO: i32 = 5;
        const FILE_END_OF_FILE_INFO: i32 = 6;
        const FILE_BEGIN: u32 = 0;
        const FILE_CURRENT: u32 = 1;

        if size >= 8 && (class == FILE_ALLOCATION_INFO || class == FILE_END_OF_FILE_INFO) {
            let length = unsafe { info.cast::<i64>().read_unaligned() };
            // Reservar espaço (AllocationSize > 0) não tem equivalente simples.
            if class == FILE_END_OF_FILE_INFO || length == 0 {
                unsafe {
                    let mut old = 0;
                    if SetFilePointerEx(file, 0, &mut old, FILE_CURRENT) == 0 {
                        return 0;
                    }
                    let done = SetFilePointerEx(file, length, ptr::null_mut(), FILE_BEGIN) != 0
                        && SetEndOfFile(file) != 0;
                    SetFilePointerEx(file, old, ptr::null_mut(), FILE_BEGIN);
                    return done as Bool;
                }
            }
        }
        unsafe { SetLastError(ERROR_INVALID_PARAMETER) };
        0
    }
}

// Só é chamada para junções/ligações simbólicas e para detectar terminais MSYS.
substitute! {IMP_GET_INFO, "_imp__GetFileInformationByHandleEx@16",
    fn GetFileInformationByHandleEx(
        _file: Handle,
        _class: i32,
        _info: *mut c_void,
        _size: u32
    ) -> Bool {
        unsafe { SetLastError(ERROR_INVALID_PARAMETER) };
        0
    }
}

// Não existe no XP de 32 bits. Só serve para a mensagem de "stack overflow".
substitute! {IMP_STACK, "_imp__SetThreadStackGuarantee@4",
    fn SetThreadStackGuarantee(_bytes: *mut u32) -> Bool {
        1
    }
}

// Existe no XP, mas a std pede FindExInfoBasic (Windows 7) e a chamada falharia.
substitute! {IMP_FIND, "_imp__FindFirstFileExW@24",
    fn FindFirstFileExW(
        name: *const u16,
        _level: i32,
        data: *mut c_void,
        _search: i32,
        _filter: *const c_void,
        _flags: u32
    ) -> Handle {
        unsafe { FindFirstFileW(name, data) }
    }
}
