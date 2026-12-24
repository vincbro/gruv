# Holes

Places where the design or the checker could accept an unsafe program, or reject a safe one. We note a hole when we find it, decide what to do, and give it a test program in `tests/programs/` that covers it. A hole is closed when its test exists and passes.

Status: **open** (no decision), **decided** (decision written in the spec, no test yet), **closed** (decided and tested).

## Entries

### UNSAFE PROGRAM ACCEPTED: an owner that is only a temporary operand of `==` or `!=` leaks

- **Status:** closed (an operand of an operator that owes memory and is not a place is `E0403`)
- **Found:** attacking ownership (slice P3e), 2026-12-24.
- **Hole:** `==` and `!=` work on pointers and read their operands in place, without moving them. That is right for a variable (`p == q` keeps both owners), but an operand that is a call result is a temporary, and an owner that is a temporary is never freed, moved or leaked. Nothing reports it (the discarded-call rule, `E0403`, only looks at a call used as a statement or as a `defer`). Every form below is accepted:

  ```gruv
  raw {
      #include <stdlib.h>
  }

  raw alloc(n: usize) @*c::void {
      return calloc(n, 1);
  }

  proc main() {
      let p = alloc(4);
      let same = p == alloc(4);       // the second pointer is never freed
      let other = alloc(4) != alloc(4); // two more are lost
      @p.free();
  }
  ```

  The same holds for a field against a call (`b.data == alloc(4)`), in an `if` condition (`if alloc(4) == alloc(4) { .. }`), in `return alloc(4) != alloc(4);` and in a loop (`while i < 3 { let same = alloc(4) == alloc(4); i += 1; }`, which loses two pointers on every pass).
- **Observed:** exit 0, nothing on stderr. Under macOS `leaks --atExit` the first program reports `3 leaks for 48 total leaked bytes` (the leak pass of `just check-memory` fails on it; the AddressSanitizer pass sees nothing, since it does not look for leaks on macOS). **Expected:** `E0403` ("the result of this call owns memory and is thrown away"), as for `alloc(4);` on a line of its own.
- **Leaning:** an operand of any operator that is not a place and owes memory is an error, or the operator takes a borrow of a temporary and the temporary must then be freed (which needs the temporary rule of "a field or a method on a call result"). The first is the simple, safe choice.
- **Test:** `tests/programs/fixleak_eq_*`, `fixleak_neq_*`, `fixleak_not_of_temp_eq`, `fixleak_temp_as_while_cond` and `fixleak_eq_named_owners_are_fine` (the safe form). `tests/programs/attack5_compare_a_pointer_after_it_was_freed` and `attack5_compare_two_named_owners_then_free_both` pin the cases around it.

### `inspect` names one disposal when the paths disagree

- **Status:** open (a tool says less than the checker knows)
- **Found:** attacking the tools on ownership programs (slice P3e), 2026-12-24.
- **Hole:** an owner that one branch frees and the other leaks is reported with a single `disposal`, the one of the first branch that was read. The checker accepts the program, since each path disposes of the owner once, but an agent that reads `"disposal": "freed"` believes that the memory is freed on every path. In:

  ```gruv
  raw {
      #include <stdlib.h>
  }

  raw alloc(n: usize) @*c::void {
      return calloc(n, 1);
  }

  proc main() {
      let d = alloc(4);
      let n = 1;
      if n == 1 {
          @d.free();
      } else {
          @d.leak();
      }
      let e = 2;
  }
  ```

  `gruv inspect FILE 17` says `"disposal": "freed"` for `d` (and `"leaked"` when the two branches are swapped). `moved` says `every_path`, which is right.
- **Leaning:** `disposal` is a list of the ways that paths end, or `mixed`, in the way that `moved` says `some_path`.
- **Test:** none yet. `tests/attack5.rs` pins the single-path cases.

### UNSAFE PROGRAM ACCEPTED: an owner freed before a loop and given a new value inside it leaks

- **Status:** closed (`ClosedLoop::renewed` in `src/check/graph.rs`: an outer owner that is not owned at the entry and is owned at the back edge is `E0402` at its assignment)
- **Found:** by the stress test of slice P3e (`tests/own_stress.rs`, seeds 1735554601 and 1735554684), 2026-12-24.
- **Hole:** an owner that has been freed, moved or leaked can be given a new value (the rule that lets a loop renew a buffer). When that happens inside a loop, the value it gets in one pass is still owned when the next pass starts, and when the loop is left, and neither is looked at:

  ```gruv
  raw {
      #include <stdlib.h>
  }

  raw alloc(n: usize) @*c::void {
      return calloc(n, 1);
  }

  proc main() {
      let mut p = alloc(4);
      @p.free();
      let mut i = 0;
      while i < 2 {
          i += 1;
          p = alloc(4);       // the second pass overwrites the first pass's pointer
      }
      // and the last one is never freed
  }
  ```

  The same holds with `@p.leak()` or a move in place of the `free`, with the new value given in only one branch of an `if` in the loop, and with a `free` in one branch of the loop body only (`p = alloc(4); if n == 1 { @p.free(); }`). Without the first `free` the program is `E0402`, and so is a `free` before the new value in the same pass, which is the form that is safe (`own_loop_replaces_an_owner_after_freeing_it`).
- **Observed:** exit 0, nothing on stderr. Under macOS `leaks --atExit` the program above reports `2 leaks for 32 total leaked bytes`. **Expected:** `E0402` at `p = alloc(4)` (a pass can start with `p` still owned), and `E0400` at the end of `main`.
- **Reading of the cause:** `src/check/graph.rs` walks a loop as its first pass and compares only what is moved at the back edge with what was moved at the entry (`ClosedLoop::again`). Where an owner stands at the back edge is not compared, and the first pass never joins it into the loop's exit, so "owned again at the end of the body" reaches neither the overwrite check nor the exit of the scope.
- **Leaning:** compare the owned set at the back edge with the owned set at the entry as well: an owner that is gone at the entry and owned at the back edge is `E0402`, and the owned set at the back edge joins the loop's exit.
- **Test:** `tests/programs/fixleak_loop_*` (unsafe forms with `free`, `leak`, a move, a branch, `continue`, `while true`, a struct owner and nested loops; safe forms that stay accepted). The two seeds are no longer skipped in `tests/own_stress.rs`. `attack5_loop_renews_a_freed_owner_and_frees_it_in_the_same_pass`, `attack5_loop_renews_a_freed_owner_and_the_zero_pass_path_frees_it_twice` and `attack5_loop_frees_and_renews_each_pass_and_frees_after` pin the forms around it.

### a `while true` that leaves through `break` after freeing is rejected

- **Status:** open (rejects a safe program)
- **Found:** attacking ownership (slice P3e), 2026-12-24.
- **Hole:** the loop condition is not looked at, so the path where the condition is false is a path out of the loop. A `while true` that can only be left through a `break` that comes after the `free` therefore reaches its end with the owner still owned. It is the ownership side of "a loop that can only leave through `return`":

  ```gruv
  raw {
      #include <stdlib.h>
  }

  raw alloc(n: usize) @*c::void {
      return calloc(n, 1);
  }

  proc main() {
      let p = alloc(4);
      let mut i = 0;
      while true {
          i += 1;
          if i == 3 {
              @p.free();
              break;
          }
      }
  }
  ```

- **Observed:** `E0400`, "`p` owns memory and goes out of scope". **Expected:** it compiles, since the loop has no way out but the `break` and `p` is freed before it.
- **Leaning:** the same as the entry above: a `while true` has no way out but its `break`s, so the path where the condition is false does not exist. Until then a program has to free after a loop whose condition can be false.
- **Test:** none yet.

### insert at the front moves what a borrow points at

- **Status:** open
- **Found:** while changing the invalidation rule, 2026-12-17.
- **Hole:** `let first = &names[0]; names.insert(0, x);`. By the rule "a borrow requires that what its key names still exists", `first` stays valid, but the element it saw moved to index 1, so it now reads `x`.
- **Leaning:** a borrow points at a place, so it reads `x`. This is memory safe, and it is the same reason `name[0] = 'B'` changes what `first` sees. The alternative is that `insert` kills borrows of the shifted range.
- **Test:** none yet.

### a slice through the middle of a UTF-8 character

- **Status:** open
- **Found:** while deciding strings, 2026-12-17.
- **Hole:** `&name[0..1]` of `"Åsa"` cuts a character in half, and `name[0] = 'B'` can overwrite half of one.
- **Leaning:** `String` ensures valid UTF-8 and indexes are bytes that must be on a character boundary.
- **Test:** none yet.

### borrows across `swap`

- **Status:** open
- **Found:** reading the spec for `swap`, 2026-12-17.
- **Hole:** `swap` exchanges the bytes of two values. A borrow into `a`'s contents points at a place, so after `swap(&mut a, &mut b)` it would see `b`'s old contents, and a stored `&a.items[0]` may require a length that `b` doesn't have.
- **Leaning:** `swap` writes both values, so it kills borrows into both unless the keys and lengths are proven to survive.
- **Test:** none yet.

### growing a list while looping over it

- **Status:** open
- **Found:** after the invalidation change, 2026-12-17.
- **Hole:** `language-spec.md` says a `push` inside `for (&xs)` is an error because it invalidates the items. Under the new rule `push` doesn't invalidate existing items, so the loop's borrow stays valid, but whether the loop then visits the new item is undecided.
- **Leaning:** keep it an error, because the iterator's position and end can't be proven against a changing length.
- **Test:** none yet.

### a borrow into a buffer reached through another buffer

- **Status:** open
- **Found:** while working out the codegen for slices, 2026-12-17.
- **Hole:** a slice of a string inside a list of lists. A borrow reaches its bytes through the owner, but the owner itself lives in a buffer that can move.
- **Leaning:** every step of the path is re-resolved from the first stable root. The cost and the stored-borrow case are open.
- **Test:** none yet.

### the order C runs arguments and operands in

- **Status:** closed (the order); the move rule below stays open
- **Found:** while checking moves in a call, 2026-12-18.
- **Hole:** C does not say in which order the arguments of a call, the operands of an operator or the fields of a compound literal run. `f(g(), h())` can run `h` first, and when both panic or have effects, the program does something the source doesn't say.
- **Decision:** the language runs operands left to right, always (`language-spec.md`, *Evaluation order*). The emitter stores operands in temporaries, in order, when two of them can panic or print, or when one calls and another reads (`f(x, bump(&mut x))`). Where at most one can have an effect the C stays as it was. `&&` and `||` keep their short circuit, and a loop condition or step that needs temporaries is emitted inside the loop.
- **Test:** `tests/programs/order_*.gruv`, run by `order_programs_hold_with_every_c_compiler` with every C compiler on the machine (`cc`, `clang`, `gcc` and `gcc-N`, when present), and `the_c_runs_effects_in_order_and_does_not_leave_it_to_the_compiler` in `tests/cli.rs`, which reads the C. Apple clang and gcc 16 on arm64 both run call arguments left to right, so the programs alone cannot fail on this machine, except `order_struct_fields`, which both ran in the order of the struct's declaration before the change.
- **Still open (rejects safe programs):** the checker still rejects a variable that one operand moves and another uses (`both(&p, @p)`, `structs_moved_and_used_in_one_call`), as it did when the order was undefined. With the order defined, `f(p.x.copy(), @p)` would be safe and `f(@p, p.x.copy())` a use after move. Left as it is, since loosening needs a test and the spec's answer.

### a borrow that is not an argument

- **Status:** open (rejects safe programs)
- **Found:** while adding borrow parameters, 2026-12-18.
- **Hole:** `let view = &p;`, a struct field that holds a borrow and a proc that returns a borrow are all safe in the spec, and the V0 compiler rejects all three. A borrow can only be passed straight into a call, where it lives for exactly that call. Anything longer needs the keys and invalidation of `trust-spec.md`.
- **Leaning:** this is the work of Phase 2, not a design question.
- **Test:** `structs_borrow_in_let`, `structs_stored_borrow` and `structs_returned_borrow` pin today's errors.

### moving a field out of a struct

- **Status:** open (rejects safe programs)
- **Found:** while adding moves, 2026-12-18.
- **Hole:** `@player.stats` moves a field out. The spec allows it through `&mut` if the field is restored before the function returns, and for an owner it leaves a partly moved struct. Neither has a rule for the checker yet, so it is an error and `.copy()` is the way out for pure data.
- **Leaning:** an owner that is partly moved cannot be used as a whole until the field is set again, and the same rule covers `&mut`.
- **Test:** `own_struct_field_moved_out` and `own_struct_field_freed_alone` pin the error for an owner (`E0348`). A struct that is about to be freed cannot give up one field, and two owners cannot be swapped: see "replacing an owner" below.

### a value moved on only some paths

- **Status:** open
- **Found:** while writing the loop check, 2026-12-18.
- **Hole:** a variable moved in one branch of an `if`, or in the right side of `&&`, is treated as moved afterwards, so using it is an error. That is safe. It is also the whole story only while every value is pure data: once a value owns memory, the spec's rule is that it is freed or moved on every path, and "moved on some" needs a decision. Either a flag at run time (hidden cost, against the spirit of the language) or an error at the join.
- **Leaning:** an error at the join, so a value is either surely moved or surely still there.
- **Test:** `structs_moved_in_one_branch` pins the use case. For owners, `own_branch_frees_in_one_only` and `own_use_after_a_conditional_free` pin the error at the join (`E0400`, `E0401`).
- **Now:** the checker works moves out over a control flow graph of each proc (`src/check/graph.rs`), where a join unites what each path moved, so "moved on some path" is what the join computes and the leaning above is what the checker does. A path that ends in `return`, `break` or `continue` adds nothing to its join, and a variable given a new value on every path is not moved after them (`flow_new_value_on_every_path`, `flow_moved_on_nested_paths_that_all_return`).
- **Found while moving to the graph (two programs the old walk accepted that use a moved value):** a loop condition that moves a variable and a body that always returns, then a use of the variable after the loop (`flow_condition_moves_then_body_returns`), and a `continue` after a move when the loop's step uses the variable (`flow_step_uses_value_moved_before_continue`). Both are errors now.

### a user proc called `copy`

- **Status:** open
- **Found:** while adding `.copy()`, 2026-12-18.
- **Hole:** `x.copy()` is built in and always wins, so a user's `proc copy(p: &Point)` can only be called as `copy(&p)` or `module::copy(&p)`. It is not unsafe, but it is a surprise.
- **Leaning:** forbid defining a proc called `copy` whose first parameter is a struct.
- **Test:** none yet.

### aliasing between a `&mut` and another borrow of the same value

- **Status:** decided by the spec, noted here so it is not rediscovered as a bug
- **Found:** while adding `&mut` parameters, 2026-12-18.
- **Hole:** `f(&mut a, &mut a)` and `f(&mut a, &a)` are accepted, since the spec says several mutable borrows may coexist within a thread. The generated C passes two pointers to one object and never marks them `restrict`, so it is defined behavior. A later optimization pass must not assume the pointers differ.
- **Test:** none yet.

### the body of a raw function is not checked, and its signature is trusted

- **Status:** decided by the spec (`raw` is where the person takes responsibility), noted here with what V0 does
- **Found:** while building `raw`, 2026-12-18.
- **Hole:** `raw f(p: &Point) { p->x = 1; }` writes through a `const` pointer, which the C compiler rejects, but a cast compiles and breaks the promise that `&` only reads. The body can also free or keep a pointer it was given, and can return a pointer to its own stack. The compiler checks the calls and nothing else, and the tags that survive a raw function are undecided.
- **Leaning:** the same as the spec. A CI ratchet that counts `raw` items (Phase 10) keeps them few, and only the standard library port is meant to use them.
- **Test:** none yet.

### `longjmp` and `exit` from a raw function

- **Status:** open
- **Found:** while building `raw`, 2026-12-18.
- **Hole:** C text can `longjmp` or `exit`, which skips everything after it, including a later `defer`. The spec says preventing `longjmp` from escaping is the programmer's responsibility.
- **Test:** none yet.

### `*c::void` can be copied, leaked and freed twice

- **Status:** closed
- **Found:** while building `*c::void`, 2026-12-18.
- **Hole:** `p.copy()` works on a `*c::void` as it does on a number, so `release(p.copy()); release(p.copy());` compiles and frees twice, and a pointer that is never released leaks. `tests/programs/ptr_round_trip.gruv` shows the pattern, with the last use moved.
- **Leaning:** `*c::void` is not `Copy`, and `Box` owns it and releases it once.
- **Decision:** every pointer is an owner (flag 45 of `book.md`): `.copy()` on one is `E0404`, and one that is not freed, moved or leaked on every path is `E0400`.
- **Test:** `own_copy_of_a_pointer`, `own_double_free`, `own_forgotten` and `own_use_after_free`.

### a parameter that has the name of a C macro

- **Status:** open
- **Found:** while building raw functions, 2026-12-18.
- **Hole:** a raw function parameter keeps its name in C. A C keyword is a clear error (`raw_param_named_like_a_c_keyword`), but a name that a header defines as a macro, like `NULL`, `EOF` or `errno`, gives a confusing C error in the proc's text.
- **Leaning:** none needed if the language server shows the C error where it happens.
- **Test:** none yet.

### a raw text that defines a name the generated code uses

- **Status:** open
- **Found:** while adding short struct names, 2026-12-18.
- **Hole:** the file's structs are also `typedef`ed under their short names (`Point`) before the first raw text. A raw text that defines the same name, or an `#include` that does, is a C error at that line. That is the intended loud failure, but nothing stops two Gruv structs of different files from having a short name that clashes with a header only in one of them. Names that start with `gruv_`, `g_` or `gs_` are the compiler's, and C text that defines one can break the program.
- **Test:** none yet.

### a frozen value that holds a pointer someone else can write

- **Status:** closed
- **Found:** while discussing freezing, 2026-12-23.
- **Hole:** freezing rejects contents that "still allow mutation, such as `&mut` fields", but the spec says nothing about `*` raw pointers. A struct with a `*c::void` field can be frozen, and since a `*c::void` can be copied (see above), another copy still reaches the same memory and can write to it from another thread. The frozen value is then not read-only.
- **Leaning:** only pure data can be frozen (numbers, chars, enums and structs made of pure data), and pure data holds no pointers of any kind, so this cannot happen. Needs the pure rule to be written in the spec.
- **Decision:** only pure data can be frozen, and a pointer anywhere inside makes a type not pure (`E0370`).
- **Test:** `freeze_struct_with_a_pointer`, `freeze_a_variable_that_holds_a_pointer`, `freeze_a_pointer`, `freeze_param_type_of_a_struct_with_a_pointer` and `freeze_field_type_of_a_struct_with_a_pointer`. A bare `*c::void` can still be copied, so a program can reach the same memory twice by that route, but not through a frozen value.

### a func that calls a raw function with side effects

- **Status:** decided
- **Found:** while splitting `func` and `proc`, 2026-12-23.
- **Hole:** a `func` may call a `raw` function, and nothing checks that its C body has no side effects. A raw `write` called from a func prints from a function that is supposed to have none, and a raw that reads a global makes a func's result depend on more than its arguments.
- **Decision:** accepted. `raw` is trusted, like `unsafe` in Rust, and is the first place to look. The toolchain counts raw functions and lists the funcs that reach one (`language-spec.md`, *Funcs and procs*).
- **Test:** `func_calls_a_raw_function` pins that a func may call one. The count and the list are not built.

### `has Copy` is accepted on a struct with a pointer field

- **Status:** closed
- **Found:** attacking the V0 compiler (slice P3a), 2026-12-24.
- **Hole:** the spec says every field of a `Copy` struct must be a number or a struct that has `Copy`, and that a pointer in a field makes a struct not pure data. The V0 compiler treats `*c::void` like a number, so `Handle has Copy;` is accepted with a `@*c::void` field. `.copy()` then duplicates the pointer, and releasing both copies is a double free. It is the same root as "`*c::void` can be copied, leaked and freed twice", reached through a struct that the `has Copy` rule should stop even while that hole is open.

  ```c
  raw {
      #include <stdlib.h>
  }
  raw alloc(bytes: usize) *c::void { return malloc(bytes); }
  raw release(p: *c::void) { free(p); }

  struct Handle {
      p: @*c::void,
  }
  Handle has Copy;

  proc main() i32 {
      let h = Handle { p: alloc(8) };
      let g = h.copy();
      release(h.p.copy());
      release(g.p.copy());
      return 0;
  }
  ```

- **Observed:** it compiles, and the program is stopped by a signal (double free). **Expected:** an error on `Handle has Copy;`, as for a non-`Copy` field (`structs_copy_of_non_copy_field`).
- **Leaning:** reject `has Copy` when a field is a pointer, whatever is decided about `*c::void` itself.
- **Decision:** `has Copy` is an error on a struct that is not pure data, whatever is decided about `*c::void` itself (`E0370`).
- **Test:** `pure_data_copy_on_a_pointer_field` is the program above, and `pure_data_copy_on_a_char_pointer_field` and `pure_data_copy_on_a_struct_that_holds_a_pointer` cover a `*c::char` and a pointer inside a nested struct. The bare pointer can still be copied: see the entry above.

### `MIN % -1` panics

- **Status:** open (rejects a safe program)
- **Found:** attacking the V0 compiler (slice P3a), 2026-12-24.
- **Hole:** `-2147483648 % -1` is `0` mathematically, and the spec lists only `MIN / -1` among the panics next to division and remainder by zero. The V0 compiler panics with `division by zero or overflow` for `%` too, on every width. In C the case is undefined (it traps on x86), so panicking is the safe direction, but the spec doesn't say it.
- **Leaning:** keep the panic, as it is the same hardware trap as the division, and add `MIN % -1` to the spec's sentence.
- **Test:** `attack_remainder_min_by_minus_one` and `attack_i64_remainder_min_by_minus_one` pin today's panic.

### a field or a method on a call result

- **Status:** open (rejects safe programs)
- **Found:** attacking the V0 compiler (slice P3a), 2026-12-24.
- **Hole:** `make().n` and `make().get()` (with `proc make() @Box`) are rejected with "`@`, `&` and `.copy()` apply to a variable or a field". Reading a number out of a fresh value, or lending it to a method for the call, is safe. The same limit rejects `peek(&make())` and `bump(&mut make())`, a borrow of a fresh value that would live for exactly the call.
- **Leaning:** a call result is a temporary that lives to the end of the statement, so reading a field or borrowing it for a call is allowed. When it owns memory, the free-or-move rule applies to it like to any owner, so `make().get()` on such an owner stays an error until a temporary can be freed.
- **Test:** `attack_field_of_returned_struct`, `attack_method_chain_on_returned_struct`, `attack_borrow_of_a_call_result` and `attack_mut_borrow_of_a_call_result` pin today's errors.

### a loop that can only leave through `return`

- **Status:** open (rejects a safe program)
- **Found:** attacking the V0 compiler (slice P3a), 2026-12-24.
- **Hole:** `proc f() i32 { while true { return 1; } }` is rejected with "can reach its end without returning a value". The condition is the literal `true` and the loop has no `break`, so the end cannot be reached.
- **Leaning:** treat a `while true` without a `break` as a loop that never completes. Until then a `return` after the loop is the way out.
- **Test:** `attack_while_true_with_return_is_missing_return` pins today's error.

### a value given a new value at the top of a loop is "moved in a loop"

- **Status:** open (rejects a safe program)
- **Found:** attacking the control-flow graph (slice P3b), 2026-12-24.
- **Hole:** the loop rule compares what is moved at the back edge with what was moved on entry. A variable moved in the body and given a new value again at the start of the next pass is never read while moved, but the comparison only sees "moved at the back edge", so the loop is rejected.

  ```c
  struct P { x: @i32, }
  proc eat(p: @P) i32 { return p.x.copy(); }

  proc main() i32 {
      let mut p = P { x: 1 };
      let mut i = 0;
      while i < 3 : (i += 1) {
          p = P { x: 2 };        // a new value before any use
          if i == 1 {
              eat(@p);
              continue;
          }
          eat(@p);
      }
      return 0;
  }
  ```

- **Observed:** error "`p` is moved in a loop, so the next pass would use it after it moved". **Expected:** accepted, since every pass writes `p` before it reads it. (Moving and writing back at the *end* of the body is accepted, see `attack_move_and_reassign_in_loop_is_safe`.)
- **Leaning:** a variable that is assigned before its first use in the body (on every path to a use) is not carried around the back edge. That needs "assigned first" computed per loop head, which the graph's single pass doesn't have.
- **Test:** `attack2_reassign_at_loop_head_is_rejected_conservatively` pins today's error.

### `check`, `c` and `signature` read every `.gruv` file in the folder

- **Status:** open (rejects a safe program)
- **Found:** attacking the tools (slice P3b), 2026-12-24.
- **Hole:** a file next to the entry file that is not valid UTF-8 and that nothing imports makes `gruv check`, `gruv c` and `gruv signature` fail with "could not read ./bin.gruv", while `gruv run` of the same entry file works. Only imported files should be read. The same input as a path in the MCP tools.

  ```sh
  mkdir t && cd t
  printf 'proc main() {}\n' > main.gruv
  printf '\xff' > bin.gruv
  gruv check main.gruv    # Error: could not read ./bin.gruv  (exit 1)
  gruv run main.gruv      # works
  ```

- **Observed:** exit 1 for `check`, `c` and `signature`; exit 0 for `run`. **Expected:** the same answer from all of them.
- **Leaning:** list the folder only to find imports, and read a file when it is imported.
- **Test:** none, since the suite cannot hold a command that should succeed and fails.

### `search` takes longer than linear time on a long query of repeated words

- **Status:** open (a hang on large input)
- **Found:** attacking the tools (slice P3b), 2026-12-24.
- **Hole:** the `search` tool and `gruv search` slow down much faster than the length of the query when it repeats words. In a debug build, `x ` repeated 1000 times takes 0.3 s, 5000 times takes 8 s, and 500000 times (1 MB, a legal MCP message) did not end in 40 s. A client that sends a big query holds the single-threaded server for as long.

  ```sh
  printf '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"search","arguments":{"query":"%s"}}}\n' \
      "$(python3 -c "print('x ' * 500000, end='')")" | gruv mcp
  ```

- **Observed:** no answer within 40 s. **Expected:** an answer in well under a second, for example by dropping repeated words and cutting the query to a few hundred words.
- **Test:** `tests/robust.rs` searches 1000 words; the long one is not in the suite since it would hang it.

### the MCP server stops at a line that is not UTF-8

- **Status:** open
- **Found:** attacking the tools (slice P3b), 2026-12-24.
- **Hole:** a line with an invalid byte on stdin ends `gruv mcp` with "Error: the connection to the client failed ... stream did not contain valid UTF-8" (exit 1), and the requests after it are never read. JSON must be UTF-8, so the server could answer that line with a parse error (`-32700`), as it does for any other line that is not JSON, and go on.

  ```sh
  printf '{"jsonrpc":"2.0","id":1,"method":"\xff"}\n{"jsonrpc":"2.0","id":2,"method":"ping"}\n' | gruv mcp
  ```

- **Observed:** no answer, exit 1, an error message and no panic. **Expected:** a `-32700` answer for line 1 and `{}` for line 2.
- **Test:** `mcp_stops_with_a_message_on_input_that_is_not_utf8` in `tests/robust.rs` pins today's end.

### a borrowing `match` locks the whole variable (safe programs rejected)

- **Status:** decided (flag 31), closes with the keys for borrows that last (C8)
- **Found:** building enums (slice C5), 2026-12-24.
- **Hole:** the names a `match &x` binds are borrows that live for a whole arm, which is the first borrow that lasts longer than a call. The checker does not know which borrow is still used, so inside the arms it rejects moving `x`, assigning it, borrowing it with `&mut`, and writing any field of it, even after the last use of the names, or of a field that the names do not point at. `match &h.shape { .. => { h.count = 1; } }` is safe and is rejected (`E0384`).
- **Observed:** `E0384`. **Expected:** accepted when the bindings are not used after the write, and when the field written is not the one matched.
- **Test:** `tests/programs/enum_field_written_inside_the_match_that_borrows_its_owner.gruv` pins the rejection, and `enum_value_moved_after_the_borrowing_match_is_fine` the case that must keep working.

### `match` and `if ... is` cannot take a value that is not a variable (safe programs rejected)

- **Status:** decided (flag 30)
- **Found:** building enums (slice C5), 2026-12-24.
- **Hole:** `match @make() { .. }` and `match &make() { .. }` are rejected (`E0383`), as is `match &mut x`, which the spec uses to change a variant. The first needs a hidden local that the arms own, the second a borrow of a temporary that lasts for the `match`, and the third a way to write through the bindings.
- **Observed:** `E0383`. **Expected:** the first accepted, and the second too once borrows last.
- **Test:** `tests/programs/enum_match_on_a_call_result.gruv` and `enum_match_on_a_mutable_borrow.gruv`.

### a C name can be shared by two enums with `__` in their names

- **Status:** open (a C compile error, and nothing unsafe)
- **Found:** building enums (slice C5), 2026-12-24.
- **Hole:** a variant is `gt_file__Enum__Variant` in C. The enum `A` with the variant `B__C` and the enum `A__B` with the variant `C` get the same C name, and the C compiler rejects the program (`E0007`) without naming the Gruv names. Struct and enum names can hold `__` as nothing forbids it.
- **Leaning:** reject `__` in the name of a type or a variant, or number the tags.

### `gruv diff` counts only the expression forms it knows

- **Status:** open
- **Found:** writing `gruv diff` (step T3), 2026-12-24.
- **Hole:** `.copy()` and `#x` are counted by a visitor over the parse tree in `src/query/diff.rs`, whose `match` on statements and expressions ends in a wildcard, because those enums are about to grow (`match`, `if ... is`). A new form that holds other expressions is not walked until it is added there, so a `.copy()` or `#x` inside it is not counted and a change that adds one is missing from the diff. That is a missed guarantee change, not an unsafe program, but it is the kind of thing `diff` exists to show.
- **Leaning:** every step that adds a statement or expression form adds it to `count_stmt` and `count_expr`, with a case in the table of `src/query/diff.rs`. A wildcard-free match would turn the omission into a compile error at the cost of a harder merge.
- **Also not reported:** enums, so an added or removed enum, variant or variant datum gives no change (the counts of `.copy()` and `#x` inside `match` arms, `if ... is` and variant data are counted); a changed body of a `raw` function (the C is not read) and a `raw` item moved from one file to another with the same text (it is `raw_removed` and `raw_added`).
- **Test:** none yet.

### a mangled C name of a generic instance can clash with a user type

- **Status:** open (a C compile error, and nothing unsafe)
- **Found:** building generics (slice C6), 2026-12-24.
- **Hole:** `Pair<i32, i32>` is `gs_main__Pair_Li32_i32_R` in C. A struct called `Pair_Li32_i32_R` in the same file has the same C name, and the C compiler rejects the program (`E0007`) without naming the Gruv names. The same holds for a proc `keep_Li32_R` against the instance `keep<i32>`. Instances of different types whose names flatten alike (`A_B` as one name against `A` and `B` as two arguments) are told apart by the `_L`/`_R` marks only as long as names hold no `__` or `_L`.
- **Leaning:** reject `_L` and `_R` in a name, or number the instances.
- **Test:** none yet.

### a generic error is reported where the instance is used, not where it is wrong

- **Status:** open
- **Found:** building generics (slice C6), 2026-12-24.
- **Hole:** a generic body is checked once with every `T` standing for an unknown type, and again for each instance. The first check finds what is wrong in the body, so the second finds nothing new in the body. What the second check can find is a type that fails its `has Copy` or purity rule (`Pair<A, B> has Copy;` with `Pair<i32, *c::void>`). That error points at the place where the instance is named, which can be in another file than the generic. It names the instance and the field, but not the argument that caused it.
- **Leaning:** name the type argument too.
- **Test:** `tests/programs/generic_has_copy_fails_for_an_instance_with_a_pointer.gruv`.

### a generic that grows its type without end is cut off at a fixed size

- **Status:** open (decided as a cap, and not the best answer)
- **Found:** building generics (slice C6), 2026-12-24.
- **Hole:** `proc grow<T>(n: i32) { grow<Pair<T, T>>(n.copy()); }` makes a new instance for each call, for ever. The compiler stops at 48 nested levels or 4096 instances (`E0391`). A program that is right and needs more than 4096 instances, or that nests 48 levels, is rejected, and one that makes a few thousand instances is slow to compile.
- **Leaning:** the same cap as Rust's recursion limit is fine; make it configurable if it is hit by real code.
- **Test:** `tests/programs/generic_proc_that_builds_a_bigger_type_each_time.gruv` and `generic_that_builds_a_bigger_type_from_itself.gruv`.

### `Maybe<i32>` is not `Copy`

- **Status:** open (a safe program is rejected)
- **Found:** building generics (slice C6), 2026-12-24.
- **Hole:** the spec says `Maybe<i32>` is `Copy` when its data is. `has Copy` is granted for a whole generic type, and the prelude gives `Maybe` none, so `let b = a.copy();` on a `Maybe<i32>` is `E0334`. Giving `Maybe` `has Copy` would grant it to `Maybe<String>` too, which is checked and rejected only where that instance is used.
- **Leaning:** a `has Copy` that holds when the arguments are pure data, written on the template.
- **Test:** none yet.

### `T` as a type argument cannot be a borrow

- **Status:** open (a safe program is rejected)
- **Found:** building generics (slice C6), 2026-12-24.
- **Hole:** `Maybe<&String>` and `some(&name)` (the spec's example of a borrowed argument) are `E0386`: a type that holds a borrow needs the keys that are not built, and a stored borrow is `E0316` in a field already.
- **Test:** `tests/programs/generic_borrow_as_a_type_argument.gruv`.

### a variant that has the name of a C macro and holds data
- **Status:** open (a C compile error, and nothing unsafe)
- **Found:** attacking enums, functions and frozen values (slice P3c), 2026-12-24.
- **Hole:** the data of a variant is a member of a union in C, named after the variant (`.as.EOF._0`). A `raw` block that includes a header defines macros in the same file, so a variant called `EOF`, `NULL`, `BUFSIZ`, `SEEK_SET`, `EXIT_SUCCESS`, `RAND_MAX`, `INT_MAX`, `CHAR_BIT`, `EDOM` or `NAN` makes the union member a macro call, and the C compiler stops. The tag (`gt_file__Ended__EOF`) is prefixed and is safe, so a variant with no data is fine, and so are names that C only reserves (`Static`, `Int`, `Void`: see `attack3_enum_variants_named_like_c_keywords`). Without the include (`#include <stdio.h>`) the same program compiles, so the error depends on a line far from the variant.

  ```c
  raw {
      #include <stdio.h>
  }
  enum Ended {
      EOF(i32),
      Open,
  }

  proc main() i32 {
      let a = Ended::EOF(3);
      return 0;
  }
  ```

- **Observed:** exit 1, "the C compiler rejected the generated code" with `expected a field designator`, and a note that `EOF` was expanded from a macro of `_stdio.h`. **Expected:** it compiles, since the name is a valid variant name (uppercase, not a Gruv keyword), or it is an error in Gruv that names the variant.
- **Leaning:** prefix the union members (`.as.v_EOF._0`), as the tags and the types are prefixed already, so that no name of the program can meet a macro. The same holds for a struct or an enum whose short name (`typedef`ed for raw code) is a macro or a type of the C library, such as `struct NULL` or `enum FILE` with `#include <stdio.h>`: that is the entry about a raw text that defines a name the generated code uses.
- **Test:** none, since the suite cannot hold a program that should compile and does not. `tests/programs/attack3_enum_variants_named_like_c_keywords.gruv` pins the names that work.

### replacing an owner, swapping two and taking one field out

- **Status:** open (rejects safe programs)
- **Found:** while building ownership (step C7), 2026-12-24.
- **Hole:** `p = alloc(8);` over an owner that still holds memory (`E0402`), `w.inner = make();` on a struct field (always `E0402`, since a field cannot be freed alone) and `@w.inner` out of a struct that is about to be freed (`E0348`) are rejected, although each is safe when the old value is freed or taken first. The checker has no partial moves, no `replace` and no `swap`, so a list that grows its buffer cannot be written in Gruv yet.
- **Leaning:** a built-in `replace(&mut place, value)` that returns the old value as an owner, and partial moves tracked per field.
- **Test:** `own_overwritten`, `own_struct_field_overwritten`, `own_loop_overwrites_an_owner` and `own_struct_field_moved_out` pin today's errors; `own_loop_replaces_an_owner_after_freeing_it` is the way out.

### every pointer is an owner, so a pointer into memory you do not own has no type

- **Status:** open (rejects safe programs)
- **Found:** while building ownership (step C7), 2026-12-24.
- **Hole:** `*T` and `@*T` are one type in the checker, and it owes a free. A raw function that returns `strchr(s, c)`, a pointer into a buffer or a static table has to claim `@*c::void`, and then the program must free or leak a pointer it does not own, which for a `free` is undefined behavior. Nothing marks which pointers really own memory, and nothing checks the claim of a `raw` signature.
- **Leaning:** a non-owning pointer type, or a borrow of a pointer with a tag for how long its target lives.
- **Test:** `own_moved_into_raw` and `ptr_in_a_struct` show the owning form; there is no program for the missing type.

### `_` in a `match` over owning data and a discarded owning result

- **Status:** decided (a default, `book.md` flag 47)
- **Found:** while building ownership (step C7), 2026-12-24.
- **Hole:** `_` would drop what an arm does not name and a call used as a statement would drop its result, both without a `free`. Both are `E0403`. That also rejects safe code: `match @slot { Slot::Full(_) => .. }` when the pointer inside could be freed by the cleanup of the whole value, and `make();` when the result is meant to leak.
- **Leaning:** `_` frees what it drops (the generated cleanup exists), and `@make().leak()` says the other.
- **Test:** `own_enum_match_owned_underscore` and `own_result_thrown_away`.

### the generated cleanup does not call a user `free`

- **Status:** open (rejects safe programs)
- **Found:** while building ownership (step C7), 2026-12-24.
- **Hole:** a type with a proc `free` of its own (a file handle that closes a descriptor) is freed by that proc when written `@f.free()`, but a struct that holds it is freed by generated C that frees pointers only. The built-in `free` of the holder is therefore `E0409`, and the holder has to be freed by hand, field by field, which `E0348` forbids. So a holder of a type with custom cleanup can only be freed by its own custom `free` that moves the fields out, which also cannot be written yet (see "replacing an owner").
- **Leaning:** the generated cleanup calls the user `free` of a field's type, and a type with a custom `free` is freed by it whenever it is dropped.
- **Test:** `own_custom_free_hidden_inside_a_struct` pins the error, `own_custom_free_is_called_by_the_method` and `own_custom_free_can_be_forgotten` the rest.

### `defer (&output)` cannot tell which variant a built value is

- **Status:** open (rejects safe programs)
- **Found:** while building `defer` (step C7), 2026-12-24.
- **Hole:** the spec's cleanup that frees a resource on `Err` only reads `output` with `if &output is Result::Err(..)`. The checker knows the variant only when the `return` builds a literal one (`return Result::Err(e)`); for `return value;` where `value` was built earlier it has no proof, checks both arms at every exit and rejects the arm that does not free (`E0400`). The spec's own example is of that second kind.
- **Leaning:** record the variant of a local at its construction and carry it through moves. `?` is built and knows the variant at its exit (`c6b_question_defer_output_sees_the_failure`), which covers the cleanup of a function that fails with `?`, and not a value built earlier.
- **Test:** `own_defer_output_frees_only_on_an_error` (a literal `return`) is accepted and `own_defer_output_error_path_is_freed` shows the form that works.

### an impossible arm of `defer (&output)` is skipped, not checked

- **Status:** open
- **Found:** while building `defer` (step C7), 2026-12-24.
- **Hole:** when the `return` builds `Result::Ok(..)`, the arm for `Err` in the deferred block is not checked at that exit, and a mistake in it (a use of a moved value) shows only at an exit where its variant is possible. If every exit builds `Ok`, an error in the `Err` arm is never reported. The program is safe, since the arm never runs, but the mistake sits in the source.
- **Leaning:** check the arm once at its place in the source with every owner assumed present.
- **Test:** `own_defer_output_with_match`.

### what `?` needs from `defer` and early returns

- **Status:** closed (decided in flags 50 to 55 and tested)
- **Found:** while building `defer` (step C7), 2026-12-24.
- **Hole:** `?` was not built, and the spec leaves open what the deferred code of a `?` sees. A `?` is one more exit, so `defer` runs at it with the same replay, and `defer (&output)` sees the `Err` or the `None` that `?` returns, so the variant is known there. The spec does not say what `?` does with owners already moved into the failing expression (they are the callee's), with the temporaries of that expression, or whether a `?` inside a deferred block is an error as `return` is (`E0407`).
- **Decided:** the failure path of a `?` is checked like a `return` (owners still held are `E0400`, naming the `?`; the deferred actions are replayed; `output` is the variant that `?` returns). The temporaries of the expression are the callee's, except an owner built earlier in the same expression, which would leak if the `?` returned: that is `E0412`. A `?` and a handler block in a deferred block are `E0407`.
- **Test:** `c6b_question_defer_output_sees_the_failure`, `c6b_question_owner_freed_by_a_defer`, `c6b_question_defers_run_in_reverse_order_on_the_way_out`, `c6b_question_in_a_deferred_block_is_an_error` and `c6b_question_earlier_owner_argument_is_an_error`.

### a held owner earlier in an expression rejects a `?` that could be handled

- **Status:** open (rejects safe programs)
- **Found:** while building `?` (step C6b), 2026-12-24.
- **Hole:** `take(make(), count()?)` is `E0412`, because the `Buf` that `make()` built is held in a temporary of the C expression while `count()` runs, and a `?` that returns would leak it. The program is safe if the temporary were freed on the way out, and the same for `take(first()?, second()?)` when the first payload owns memory. The checker has no name for such a temporary, so it cannot free it.
- **Leaning:** keep the rule, which is easy to explain: bind the earlier value with `let`. The alternative is to store each owning operand in a hidden variable that the exit frees.
- **Test:** `c6b_question_earlier_owner_argument_is_an_error`, `c6b_question_two_owning_payloads_in_one_call_is_an_error` and `c6b_question_owning_payload_then_a_number_is_fine`.

### `?` and handler blocks are rejected in places where they would be safe

- **Status:** open (rejects safe programs)
- **Found:** while building `?` (step C6b), 2026-12-24.
- **Hole:** (1) a `?` or handler block in a deferred block is `E0407`, but a handler that gives a value with `out` and stays in the block leaves nothing, and the spec only says `?` cannot leave a deferred block. (2) A handler block in the header of a `while` is `E0415`: the header runs on every pass, and a `break` or `continue` there would have to name the loop that is being entered. (3) A `Result` error that is not the same type as the proc's (`Result<T, Small>` into `Result<U, Big>`) is `E0411`, where the spec says "compatible", which needs conversion. (4) `?` on an enum of your own, on `is` and on a borrow (`&user.manager?`) are `E0410` or parse errors.
- **Leaning:** (1) allow a handler that stays in the block; (2) allow the handler with `out` only; (3) wait for an ability for conversion; (4) wait for borrows that last and for the narrowed enum.
- **Test:** `c6b_handler_in_a_deferred_block_is_an_error`, `c6b_handler_in_a_while_header_is_an_error`, `c6b_question_error_type_differs_is_an_error` and `c6b_handler_on_a_custom_enum_is_not_built`.

### the language server does not see inside a handler block

- **Status:** open
- **Found:** while building `?` (step C6b), 2026-12-24.
- **Hole:** the language server finds the variables in scope from the statements of a proc, and a handler block is inside an expression. Hover and go to definition on a variable declared in a handler block, or on the name of `? (name)`, find nothing. Names of the proc that are used inside the block do work. It is a missing answer and not a wrong one.
- **Leaning:** walk the statements of a handler when the cursor is inside the `?`.
- **Test:** none.

### a `pub` generic proc cannot be called with a private type of the caller

- **Status:** open (a safe program is rejected)
- **Found:** attacking generics (slice P3d), 2026-12-24.
- **Hole:** an instance of a `pub` generic proc is checked as a `pub` item, so its signature may not show a type that is private to the file that asks for the instance. Two files:

  ```c
  // lib.gruv
  pub proc wrap<T>(a: T) Maybe<T> {
      return Maybe::Some(a);
  }

  // main.gruv
  import lib;

  struct Mine {
      n: i32,
  }

  proc main() i32 {
      let m = lib::wrap(Mine { n: 9 });
      match @m {
          Maybe::Some(x) => { return x.n.copy(); }
          Maybe::None => { return 0; }
      }
  }
  ```

  The same holds for `pub proc two<T>(a: &T) i32` called with `&Mine`.
- **Observed:** `E0330`, "`pub` `wrap` shows the private type `Mine`, mark it `pub` too", at a position in `main.gruv` (line 5, or `1:1` for the borrowing case) that is not where the call is. **Expected:** it runs and exits with 9: the instance is made for `main` and shows `Mine` to nobody else. With `pub struct Mine` it works (`attack4_generic_lib_generic_proc_with_a_pub_type_of_main`).
- **Leaning:** check the privacy rule on the template, where the signature is written, and not on each instance.
- **Test:** none, since the suite cannot hold a program that should compile and does not.

### `Box<i32> has Copy;` gives `Copy` to every instance of `Box`

- **Status:** open (accepted, and not what it says; nothing unsafe, since each instance is checked)
- **Found:** attacking generics (slice P3d), 2026-12-24.
- **Hole:** `has Copy` on a generic type takes names of parameters (`Pair<A, B> has Copy;`), and `Box<i32> has Copy;` is accepted without an error, as if `i32` were a parameter name. A reader takes it as "`Box<i32>` is `Copy`", and `Box<bool>` and every other pure instance get `Copy` too (`Box<*c::void>` is `E0370` where it is used).

  ```c
  struct Box<T> {
      inner: T,
  }
  Box<i32> has Copy;

  proc main() i32 {
      let b = Box { inner: true };
      let c = b.copy();
      return 0;
  }
  ```

- **Observed:** it compiles. **Expected:** an error that says the clause names parameters (`E0392`, as for `Pair has Copy;`), or `Copy` for `Box<i32>` only, once the spec says how a per-instance clause is written (see *Open questions*, "Generics, `has Copy`").
- **Leaning:** `E0392` for an argument that is not a parameter of the template.
- **Test:** none yet.

### type arguments are worked out from left to right and not from a later argument

- **Status:** open (a safe program is rejected)
- **Found:** attacking generics (slice P3d), 2026-12-24.
- **Hole:** `unwrap_or(Maybe::None, 5)` for `proc unwrap_or<T>(m: @Maybe<T>, d: T) T` is `E0387`: the `T` of `Maybe::None` is looked for in the first argument alone, and the `5` that fixes it comes after. `unwrap_or(5, Maybe::None)` works (`attack4_generic_default_argument_before_the_maybe`), and so does `let a: Maybe<i32> = Maybe::None; unwrap_or(@a, 5)`. The same goes for `let a = Maybe::None; take(@a);` (`attack4_generic_none_inferred_from_a_later_use`, which pins the default of flag 44).
- **Observed:** `E0387`, "cannot tell what `T` is in `Maybe`". **Expected by the spec:** nothing is said beyond "worked out from what is built, from the type that is expected and from the arguments of a call".
- **Leaning:** check the arguments that fix a parameter first, then the ones that leave it open.
- **Test:** `tests/programs/attack4_generic_none_inferred_from_a_later_use.gruv` (the error, as it is today).

### a method on `Maybe` or `Result` cannot be written, and the error asks for an impossible import

- **Status:** open (a safe program is rejected, and the message misleads)
- **Found:** attacking generics (slice P3d), 2026-12-24.
- **Hole:** a proc whose first parameter is a `Maybe` is a method only in the file that defines the enum, and `Maybe` is defined in the prelude, which no file can import.

  ```c
  proc is_some<T>(m: &Maybe<T>) i32 {
      return 1;
  }

  proc main() i32 {
      let m: Maybe<i32> = Maybe::Some(3);
      return m.is_some();
  }
  ```

  The same program with `is_some(&m)` works (`attack4_generic_proc_taking_a_prelude_maybe_by_borrow`).
- **Observed:** `E0309`, "`gruv` is not imported, add `import gruv;`", and `gruv` can be imported by nobody (flag 41). **Expected:** a method call, or an error that says a method of a prelude type needs the call written as `is_some(&m)`.
- **Leaning:** the second, until the standard library holds `Maybe` and `Result`.
- **Test:** none yet.

### `raw` code cannot name the type of an instance

- **Status:** open (a safe program is rejected; the work-around is to take a borrow)
- **Found:** attacking generics (slice P3d), 2026-12-24.
- **Hole:** a struct of the file is `typedef`ed to its short name for raw code (`Point`), and an instance is not: `gs_<file>__Pair_Li32_i32_R` is the only name, and it holds the name of the file. A `raw` function can take an instance (`&Pair<i32, i32>` is `const gs_..*` and `p->first` works), but it cannot declare or return one.

  ```c
  struct Pair<A, B> {
      first: A,
      second: B,
  }

  raw make() Pair<i32, i32> {
      Pair_Li32_i32_R p;
      p.first = 4;
      p.second = 5;
      return p;
  }

  proc main() i32 {
      let p = make();
      return p.first + p.second;
  }
  ```

- **Observed:** the C compiler rejects it ("use of undeclared identifier"), and the name that works depends on the file name. **Expected:** it exits with 9, or an error in Gruv that says a `raw` function cannot return an instance.
- **Leaning:** a `typedef` of the short form of the name (`Pair_Li32_i32_R`) for raw code, as for structs.
- **Test:** none, since the suite cannot hold a program that should compile and does not.

### a generic proc can drop a bare `T`, and `T` has no methods but gives an empty message

- **Status:** closed by C7 (ownership). A generic body that drops a plain `T` is `E0400`, and `@a.free()` on a `T` is accepted. `attack4_generic_overflow_inside_a_generic_proc`, `attack4_generic_default_argument_before_the_maybe` and `attack4_generic_return_the_same_owner_in_two_paths` now hand over what they do not return with `@x.leak()`.
- **Found:** attacking generics (slice P3d), 2026-12-24.
- **Hole:** the spec says the body of a generic proc must pass a plain `T` on exactly once on every path, and cannot drop it. The checker accepts a body that never uses it:

  ```c
  proc dropit<T>(a: T) {
      return;
  }

  raw mk() Holder { .. }   // a struct that holds a pointer

  proc main() i32 {
      dropit(mk());
      return 0;
  }
  ```

  The pointer is lost. A non-generic proc that drops an `@Holder` is accepted the same way until `free`, `leak` and "freed, moved or leaked on every path" are built (C7). Also, `@value.free()` on a `T` (the spec's `consume<T>`) gives `E0309` "`` is not imported, add `import ;`", with an empty name, where `@x.free()` on an `i32` says "`i32` has no method `free`".
- **Observed:** it compiles, and the empty-named import error. **Expected:** the first is an error once ownership is checked; the second says "`T` has no method `free`".
- **Leaning:** both with C7.
- **Test:** `own_generic_drops_a_bare_t` is not needed: the three attack4 programs above carry it.

### a generic proc cannot ask for pure data, so `#Box<T>` is rejected for numbers too

- **Status:** open (a safe program is rejected; already in *Open questions*)
- **Found:** attacking generics (slice P3d), 2026-12-24.
- **Hole:** in the generic body `T` is not pure data, so a parameter `#Box<T>` is `E0370` at the definition, and `peek(f)` with a frozen `Box<i32>` is never reached:

  ```c
  struct Box<T> {
      inner: T,
  }

  func peek<T>(b: #Box<T>) i32 {
      return 1;
  }

  proc main() i32 {
      let b = Box { inner: 3 };
      let f = #b;
      return peek(f);
  }
  ```

- **Observed:** `E0370`, "`Box<T>` is not pure data, its field `inner` is a pointer" (it is not a pointer, it is unknown). **Expected by the spec:** nothing; the bound that asks for pure data is open (*Frozen data*).
- **Leaning:** the message says "a type parameter is not known to be pure data".
- **Test:** none yet. `attack4_generic_proc_takes_a_frozen_instance_of_a_parameter` pins the pointer case.

### spec examples of the generics section that the compiler does not accept

- **Status:** decided late (spec and compiler differ; none of them is unsafe)
- **Found:** running the examples of *Generics* in `language-spec.md` (slice P3d), 2026-12-24.
- **Accepted:** `proc some<T>(a: T) Maybe<T>` with `some(@name)`, the `Shape::Circle` `if &shape is` example, `Maybe`/`Result` with `match &result`.
- **Not accepted:**
  - `let x = some(&name);` (`Maybe<&String>`): `E0343` "a borrow can only be passed straight to a call for now", a message for a call that is a call. A borrowed type argument is flag 35 and the entry "`T` as a type argument cannot be a borrow".
  - `struct Pair<T> { first: mut T, second: mut T }`: `E0201` "expected a type, found `mut`". The V0 compiler writes a field as `@mut T`.
  - `proc unwrap<T>(value: @Maybe<@T>) @T` with no body: `E0201` "expected `{`", since a signature alone is not a proc yet (abilities have them).
  - `proc duplicate<T has Clone>(..) @Result<@T, @AllocError>`: `E0390`, bounds are not built (flag 37), and `AllocError` and `.clone()` do not exist yet.
  - `proc consume<T>(value: @T) { @value.free(); }`: the empty-name import error of the entry above, and `free` waits for C7.
- **Test:** none: each is a different error today, and `attack4_generic_proc_gets_a_borrow_for_a_bare_parameter` and `attack4_generic_bound_is_not_built` pin two of them.
