use std::collections::{HashSet, VecDeque};

use inkwell::llvm_sys::core::{
    LLVMGetFirstBasicBlock, LLVMGetFirstInstruction, LLVMGetFirstUse, LLVMGetNextBasicBlock,
    LLVMGetNextInstruction, LLVMGetNumOperands, LLVMGetOperand, LLVMIsAConstant, LLVMIsAFunction,
};
use inkwell::llvm_sys::prelude::LLVMValueRef;
use inkwell::module::Module;
use inkwell::values::{AsValueRef, FunctionValue};

/// What a program never reaches is not built. The lowering writes a body
/// because a root or a call names it, and this walk takes the module apart from
/// those roots — the entry point, the names the build asks to keep, and
/// whatever the data names — following the references the lowering really
/// wrote. A body nothing needs is gone before the pass manager sees it, and so
/// is a promise nothing means: the lowering names every function the program
/// declares before it writes any of them, so a declaration nothing calls is
/// what an unreached body leaves behind.
///
/// A pair of dead functions that call one another would stay, as it does in
/// LLVM's own dead-global pass: neither is ever free of uses, and deleting one
/// would leave the other holding a reference to nothing. The lowering never
/// writes such a pair, because nothing ever named it.
pub(crate) fn drop_what_nothing_reaches(module: &Module<'static>, keep: &[String]) {
    let mut reached: HashSet<String> = HashSet::new();
    let mut queue: VecDeque<FunctionValue<'static>> = VecDeque::new();
    if let Some(entry) = module.get_function("main") {
        record(entry, &mut reached, &mut queue);
    }
    for name in keep {
        if let Some(function) = module.get_function(name) {
            record(function, &mut reached, &mut queue);
        }
    }
    for variable in module.get_globals() {
        if let Some(initializer) = variable.get_initializer() {
            unsafe { hold(initializer.as_value_ref(), &mut reached, &mut queue) };
        }
    }
    while let Some(function) = queue.pop_front() {
        walk(function, &mut reached, &mut queue);
    }
    let mut unreached: Vec<FunctionValue<'static>> = module
        .get_functions()
        .filter(|function| function.get_first_basic_block().is_some())
        .filter(|function| !reached.contains(&spelled(function)))
        .collect();
    while !unreached.is_empty() {
        let before = unreached.len();
        unreached.retain(|function| {
            if unsafe { LLVMGetFirstUse(function.as_value_ref()) }.is_null() {
                unsafe { function.delete() };
                return false;
            }
            true
        });
        if unreached.len() == before {
            break;
        }
    }
    // A promise nobody means anything by is not written into an object file
    // either. The lowering declares every function of the program before it
    // writes any body, so a declaration nothing calls is what a body that was
    // never reached leaves behind.
    for function in module.get_functions() {
        if function.get_first_basic_block().is_some() {
            continue;
        }
        if unsafe { LLVMGetFirstUse(function.as_value_ref()) }.is_null() {
            unsafe { function.delete() };
        }
    }
}

fn spelled(function: &FunctionValue<'static>) -> String {
    function.get_name().to_string_lossy().into_owned()
}

fn record(
    function: FunctionValue<'static>,
    reached: &mut HashSet<String>,
    queue: &mut VecDeque<FunctionValue<'static>>,
) {
    if reached.insert(spelled(&function)) {
        queue.push_back(function);
    }
}

/// A function a value names is reached, and so is everything the value holds:
/// a table of functions is one value that names all of them.
unsafe fn hold(
    value: LLVMValueRef,
    reached: &mut HashSet<String>,
    queue: &mut VecDeque<FunctionValue<'static>>,
) {
    if value.is_null() {
        return;
    }
    if !unsafe { LLVMIsAFunction(value) }.is_null() {
        if let Some(function) = unsafe { FunctionValue::new(value) } {
            record(function, reached, queue);
        }
        return;
    }
    if unsafe { LLVMIsAConstant(value) }.is_null() {
        return;
    }
    let count = unsafe { LLVMGetNumOperands(value) } as u32;
    for index in 0..count {
        unsafe { hold(LLVMGetOperand(value, index), reached, queue) };
    }
}

fn walk(
    function: FunctionValue<'static>,
    reached: &mut HashSet<String>,
    queue: &mut VecDeque<FunctionValue<'static>>,
) {
    let mut block = unsafe { LLVMGetFirstBasicBlock(function.as_value_ref()) };
    while !block.is_null() {
        let mut instruction = unsafe { LLVMGetFirstInstruction(block) };
        while !instruction.is_null() {
            let count = unsafe { LLVMGetNumOperands(instruction) } as u32;
            for index in 0..count {
                unsafe { hold(LLVMGetOperand(instruction, index), reached, queue) };
            }
            instruction = unsafe { LLVMGetNextInstruction(instruction) };
        }
        block = unsafe { LLVMGetNextBasicBlock(block) };
    }
}
