//! The few functions of LLVM that are needed, by its C interface.
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::{null, null_mut};
use std::sync::Once;

type P = *mut c_void;
extern "C" {
    fn LLVMContextCreate() -> P;
    fn LLVMContextDispose(context: P);
    fn LLVMCreateMemoryBufferWithMemoryRangeCopy(data: *const u8, size: usize, name: *const c_char) -> P;
    fn LLVMDisposeMemoryBuffer(buffer: P);
    fn LLVMGetBufferStart(buffer: P) -> *const u8;
    fn LLVMGetBufferSize(buffer: P) -> usize;
    fn LLVMParseIRInContext(context: P, buffer: P, module: *mut P, message: *mut *mut c_char) -> c_int;
    fn LLVMPrintModuleToString(module: P) -> *mut c_char;
    fn LLVMDisposeMessage(message: *mut c_char);
    fn LLVMDisposeModule(module: P);
    fn LLVMLinkModules2(into: P, from: P) -> c_int;
    fn LLVMGetNamedFunction(module: P, name: *const c_char) -> P;
    fn LLVMGetNamedGlobal(module: P, name: *const c_char) -> P;
    fn LLVMPrintValueToString(value: P) -> *mut c_char;
    fn LLVMDeleteGlobal(global: P);
    fn LLVMGetFirstFunction(module: P) -> P;
    fn LLVMGetNextFunction(function: P) -> P;
    fn LLVMIsDeclaration(function: P) -> c_int;
    fn LLVMSetLinkage(function: P, linkage: c_int);
    fn LLVMVerifyModule(module: P, action: c_int, message: *mut *mut c_char) -> c_int;
    fn LLVMGetTargetFromTriple(triple: *const c_char, target: *mut P, message: *mut *mut c_char) -> c_int;
    fn LLVMCreateTargetMachine(target: P, triple: *const c_char, cpu: *const c_char, features: *const c_char, level: c_int, relocation: c_int, model: c_int) -> P;
    fn LLVMDisposeTargetMachine(machine: P);
    fn LLVMCreatePassBuilderOptions() -> P;
    fn LLVMDisposePassBuilderOptions(options: P);
    fn LLVMRunPasses(module: P, passes: *const c_char, machine: P, options: P) -> P;
    fn LLVMGetErrorMessage(error: P) -> *mut c_char;
    fn LLVMTargetMachineEmitToMemoryBuffer(machine: P, module: P, kind: c_int, message: *mut *mut c_char, buffer: *mut P) -> c_int;
    fn LLVMCreateDisasmCPUFeatures(triple: *const c_char, cpu: *const c_char, features: *const c_char, info: P, tag: c_int, a: *const c_void, b: *const c_void) -> P;
    fn LLVMDisasmInstruction(disassembler: P, bytes: *const u8, size: u64, pc: u64, text: *mut c_char, room: usize) -> usize;
    fn LLVMOrcCreateLLJIT(made: *mut P, builder: P) -> P;
    fn LLVMOrcLLJITGetMainJITDylib(jit: P) -> P;
    fn LLVMOrcLLJITAddObjectFile(jit: P, library: P, object: P) -> P;
    fn LLVMOrcLLJITLookup(jit: P, address: *mut u64, name: *const c_char) -> P;
    fn LLVMInitializeAMDGPUTargetInfo();
    fn LLVMInitializeAMDGPUTarget();
    fn LLVMInitializeAMDGPUTargetMC();
    fn LLVMInitializeAMDGPUAsmPrinter();
    fn LLVMInitializeAMDGPUDisassembler();
    fn LLVMInitializeX86TargetInfo();
    fn LLVMInitializeX86Target();
    fn LLVMInitializeX86TargetMC();
    fn LLVMInitializeX86AsmPrinter();
}

/// What code is made for.
pub struct Goal {
    pub triple: &'static str,
    pub cpu: &'static str,
    pub features: &'static str,
}
/// The RX 7600 (Navi 33).
pub const CARD: Goal = Goal { triple: "amdgcn--", cpu: "gfx1102", features: "-real-true16" };
/// This PC, to compare.
pub const PC: Goal = Goal { triple: "x86_64-unknown-linux-gnu", cpu: "x86-64-v3", features: "" };

fn begin() {
    static ONCE: Once = Once::new();
    // SAFETY: these only fill LLVM's list of targets, once.
    ONCE.call_once(|| unsafe {
        LLVMInitializeAMDGPUTargetInfo();
        LLVMInitializeAMDGPUTarget();
        LLVMInitializeAMDGPUTargetMC();
        LLVMInitializeAMDGPUAsmPrinter();
        LLVMInitializeAMDGPUDisassembler();
        LLVMInitializeX86TargetInfo();
        LLVMInitializeX86Target();
        LLVMInitializeX86TargetMC();
        LLVMInitializeX86AsmPrinter();
    });
}

fn c(text: &str) -> CString {
    CString::new(text.replace('\0', " ")).unwrap()
}

/// Takes a message of LLVM's over.
unsafe fn message(text: *mut c_char) -> String {
    if text.is_null() {
        return "LLVM says nothing more".into();
    }
    let copy = CStr::from_ptr(text).to_string_lossy().into_owned();
    LLVMDisposeMessage(text);
    copy
}

struct Context(P);
impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: made by LLVMContextCreate, and nothing in it is used after this.
        unsafe { LLVMContextDispose(self.0) }
    }
}

unsafe fn buffer(data: &[u8]) -> P {
    LLVMCreateMemoryBufferWithMemoryRangeCopy(data.as_ptr(), data.len(), c"shader".as_ptr())
}

/// Takes bitcode, and also LLVM's text.
unsafe fn read_bitcode(context: &Context, data: &[u8]) -> Result<P, String> {
    let (mut module, mut said) = (null_mut(), null_mut());
    if LLVMParseIRInContext(context.0, buffer(data), &mut module, &mut said) != 0 {
        return Err(format!("this is not a shader that LLVM can read: {}", message(said)));
    }
    Ok(module)
}

unsafe fn entry_of(module: P) -> P {
    LLVMGetNamedFunction(module, c"card_main".as_ptr())
}

/// Bitcode as text.
pub fn text(bitcode: &[u8]) -> Result<String, String> {
    begin();
    // SAFETY: everything made here is given back here; the text is copied first.
    unsafe {
        let context = Context(LLVMContextCreate());
        let module = read_bitcode(&context, bitcode)?;
        let text = message(LLVMPrintModuleToString(module));
        LLVMDisposeModule(module);
        Ok(text)
    }
}

/// Text after `passes`, as text.
pub fn improve(text: &str, passes: &str) -> Result<String, String> {
    begin();
    // SAFETY: as in `text`.
    unsafe {
        let context = Context(LLVMContextCreate());
        let module = read_bitcode(&context, text.as_bytes())?;
        let options = LLVMCreatePassBuilderOptions();
        let error = LLVMRunPasses(module, c(passes).as_ptr(), null_mut(), options);
        LLVMDisposePassBuilderOptions(options);
        let result = if error.is_null() { Ok(message(LLVMPrintModuleToString(module))) } else { Err(CStr::from_ptr(LLVMGetErrorMessage(error)).to_string_lossy().into_owned()) };
        LLVMDisposeModule(module);
        result
    }
}

/// Whether something is left in the list of functions that run before all others. An empty list is taken away.
unsafe fn starts_left(module: P) -> bool {
    let list = LLVMGetNamedGlobal(module, c("llvm.global_ctors").as_ptr());
    if list.is_null() {
        return false;
    }
    let empty = message(LLVMPrintValueToString(list)).contains("global [0 x ");
    if empty {
        LLVMDeleteGlobal(list);
    }
    !empty
}

/// Text to an object file (ELF): with `library` (bitcode) put in, after `passes`.
pub fn compile(goal: &Goal, text: &str, library: Option<&[u8]>, passes: &str) -> Result<Vec<u8>, String> {
    begin();
    // SAFETY: as above; the buffer of the text belongs to LLVMParseIRInContext, the library's module to LLVMLinkModules2.
    unsafe {
        let context = Context(LLVMContextCreate());
        let (mut module, mut said) = (null_mut(), null_mut());
        if LLVMParseIRInContext(context.0, buffer(text.as_bytes()), &mut module, &mut said) != 0 {
            return Err(format!("the text is wrong: {}", message(said)));
        }
        if let Some(library) = library {
            if LLVMLinkModules2(module, read_bitcode(&context, library)?) != 0 {
                return Err("the library does not fit".into());
            }
            // so that what isn't used, or is built in, falls away
            let mut function = LLVMGetFirstFunction(module);
            while !function.is_null() {
                if LLVMIsDeclaration(function) == 0 && !std::ptr::eq(function, entry_of(module)) {
                    LLVMSetLinkage(function, 8);
                }
                function = LLVMGetNextFunction(function);
            }
        }
        if LLVMVerifyModule(module, 2, &mut said) != 0 {
            return Err(format!("the module is wrong: {}", message(said)));
        }
        let (triple, mut target) = (c(goal.triple), null_mut());
        if LLVMGetTargetFromTriple(triple.as_ptr(), &mut target, &mut said) != 0 {
            return Err(message(said));
        }
        let machine = LLVMCreateTargetMachine(target, triple.as_ptr(), c(goal.cpu).as_ptr(), c(goal.features).as_ptr(), 2, 2, 0);
        let options = LLVMCreatePassBuilderOptions();
        let error = LLVMRunPasses(module, c(passes).as_ptr(), machine, options);
        LLVMDisposePassBuilderOptions(options);
        let result = if !error.is_null() {
            Err(CStr::from_ptr(LLVMGetErrorMessage(error)).to_string_lossy().into_owned())
        } else if library.is_some() && starts_left(module) {
            // the card has nobody who would run it
            if std::env::var_os("SHADER_IR").is_some() {
                eprintln!("{}", message(LLVMPrintModuleToString(module)));
            }
            Err("a start function that could not be worked out beforehand".into())
        } else {
            if std::env::var_os("SHADER_IR").is_some() {
                eprintln!("{}", message(LLVMPrintModuleToString(module)));
            }
            let mut object = null_mut();
            if LLVMTargetMachineEmitToMemoryBuffer(machine, module, 1, &mut said, &mut object) != 0 {
                Err(message(said))
            } else {
                let bytes = std::slice::from_raw_parts(LLVMGetBufferStart(object), LLVMGetBufferSize(object)).to_vec();
                LLVMDisposeMemoryBuffer(object);
                Ok(bytes)
            }
        };
        LLVMDisposeModule(module);
        LLVMDisposeTargetMachine(machine);
        result
    }
}

/// Reads the card's code back into words.
pub struct Reader(P);
impl Reader {
    pub fn new() -> Reader {
        Reader::with(CARD.features)
    }
    /// Also reads code that uses both halves of a register for numbers of their own, as Mesa's does (and ours doesn't).
    pub fn halves() -> Reader {
        Reader::with("+real-true16")
    }
    fn with(features: &str) -> Reader {
        begin();
        // SAFETY: plain call with texts that live long enough.
        Reader(unsafe { LLVMCreateDisasmCPUFeatures(c(CARD.triple).as_ptr(), c(CARD.cpu).as_ptr(), c(features).as_ptr(), null_mut(), 0 as c_uint as c_int, null(), null()) })
    }
    /// The instruction at the start of `code`, and its length in bytes.
    pub fn read(&self, code: &[u8]) -> Option<(String, usize)> {
        let mut text = [0u8; 512];
        // SAFETY: both ranges are ours, with their true sizes; LLVM ends the text with a zero.
        let size = unsafe { LLVMDisasmInstruction(self.0, code.as_ptr(), code.len() as u64, 0, text.as_mut_ptr().cast(), text.len()) };
        let end = text.iter().position(|&b| b == 0)?;
        (size != 0).then(|| (String::from_utf8_lossy(&text[..end]).trim().to_string(), size))
    }
}
impl Default for Reader {
    fn default() -> Self {
        Self::new()
    }
}

/// Makes a function of an object file for this PC callable. It stays until the program ends.
pub fn load(object: &[u8], name: &str) -> Result<u64, String> {
    begin();
    // SAFETY: the object is copied; LLVM keeps the copy.
    unsafe {
        let check = |error: P| if error.is_null() { Ok(()) } else { Err(CStr::from_ptr(LLVMGetErrorMessage(error)).to_string_lossy().into_owned()) };
        let (mut jit, mut address) = (null_mut(), 0);
        check(LLVMOrcCreateLLJIT(&mut jit, null_mut()))?;
        check(LLVMOrcLLJITAddObjectFile(jit, LLVMOrcLLJITGetMainJITDylib(jit), buffer(object)))?;
        check(LLVMOrcLLJITLookup(jit, &mut address, c(name).as_ptr()))?;
        Ok(address)
    }
}
