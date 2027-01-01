# The declaration work stops copying

Phase: 0. Status: landed.

Three commits, one theme: the compiler was spending its time on a big program
moving the same declarations around, rather than reading them.

| Commit | What |
|---|---|
| `383afe5` | the walk that decides who carries the allocator walks every body at once |
| `0ace80a` | a program's names are spelled on every core and kept in one table |
| `4df3725` | the flat program the lowering works on is made where the declarations lie |

## The allocator walk walks every body at once

One body's scan needs nothing from any other body: it borrows the two sets the
program's spellings make up — every field written `string`, every function
written as returning one — and reports what its own body allocates, calls and
reads. What comes back is read by position afterwards: the calls written out, the
edges backwards from an allocator, the queue that spreads the need. So the order
the work finishes in cannot change which functions carry the allocator, only how
fast that is settled.

## A program's names are spelled on every core, and kept in one table

Spelling a declaration's qualified name — `math.sqrt`, `p042.measure.add2` — needs
nothing from any other declaration, so the nine thousand names of a big program
are spelled on every core. What a name *means* is settled afterwards, one
declaration at a time in the order the program wrote them: whether something was
already called that, and what is said about it when it was. A program with two of
one name is therefore told about the same two definitions, in the same order,
however the spelling was spread.

What a name means and where it was first written were kept in two tables, so
saying one thing about a name meant looking it up twice and allocating its string
twice. They are one table now. The newest spelling is what the name means, as it
has always been, and the place kept is where the program first wrote it — so a
name defined three times is still shown against the first of them, which is what
the corpus's duplicate-name fixtures pin.

## The flat program is made where the declarations lie

A declaration inside a module is known by where it lives, so the lowering has
always worked on one flat program that says so. It built that program by cloning
every declaration — every body, every statement — in order to change one name in
it: nine thousand copies for nine thousand renames.

The declarations are moved out of their modules and renamed where they lie, and
it is the program that is flattened. That is why `Emitter::lower`,
`CompiledModule::build`, `build_with_line_tables` and `build_without_entry` take
`&mut Program` now: the move needs a program it may change. Nothing downstream
reads the modules again — what a package holds is in the list, in the order the
program wrote it — and the modules left behind are empty markers that still name
the place their contents live, because `mod c;` says nothing else and a module
with a body still names somewhere.

Flattening a program that is flat already changes nothing, and that is now a test
rather than an argument: `ir.rs`'s
`a_program_the_lowering_flattened_can_be_lowered_again` lowers the same program
twice and asks the object for `m.double` exactly once. It matters because
`build` is now allowed to be handed a program twice — and one of the codegen
tests, the one that builds the same source at two optimisation levels, does
exactly that.

## Numbers

Two binaries of this repository, run back to back in the same minute, medians of
nine runs. Against the binary before all three:

| What | before | after |
|---|---|---|
| debug build, 150 packages | 295 ms | 243 ms |
| check of the same program | 141 ms | 137 ms |
| debug build, 3,002 functions | 120 ms | 116 ms |

One sitting of `bench.sh` afterwards, with `RUNS=9`:

| What | first build | kept |
|---|---|---|
| 150 packages, 9,227 declarations | 246 ms | 135 ms |
| the same program checked | 135 ms | 16 ms |
| twenty tests of it | 691 ms | 161 ms |
| 3,002 functions, three reached | 114 ms | 72 ms |
| `hello.dux` | 45 ms | 15 ms |

59 suites, unchanged, which is the part worth stating: the corpus pins the
package walls, the `private` refusals, the shadowed module names and every
fixture's stdout and stderr, and all of it says the same thing it said before.
The stage that was 32 ms of renaming is now about 2, and the front end is the
larger half of a big build rather than two fifths of it — which is why
[what-is-left.md](what-is-left.md) puts the type checker first among what
remains.
