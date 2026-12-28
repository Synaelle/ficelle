// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Most of the lists below come from the grammars of highlight.js 11, which is
// under this licence:
//
// BSD 3-Clause License
//
// Copyright (c) 2006, Ivan Sagalaev.
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//
// * Redistributions of source code must retain the above copyright notice, this
//   list of conditions and the following disclaimer.
//
// * Redistributions in binary form must reproduce the above copyright notice,
//   this list of conditions and the following disclaimer in the documentation
//   and/or other materials provided with the distribution.
//
// * Neither the name of the copyright holder nor the names of its
//   contributors may be used to endorse or promote products derived from
//   this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
// FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
// DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
// SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
// CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
// OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
// OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

//! The words each language gives a meaning. Every list is in the order of its
//! bytes with one space between words: it is searched by halves.

pub(super) const BASH_KEYWORDS: &str = "\
    alias arch autoload b2sum base32 base64 basename bg bind bindkey break builtin bye caller \
    cap case cat cd chcon chdir chgrp chmod chown chroot cksum clone comm command comparguments \
    compcall compctl compdescribe compfiles compgroups compquote comptags comptry compvalues \
    continue coproc cp csplit cut date dd declare df dir dircolors dirname dirs disable disown \
    do done du echo echotc echoti elif else emulate enable env esac eval exec exit expand export \
    expr factor fc fg fi float fmt fold for function functions getcap getln getopts groups hash \
    head help history hostid id if in integer jobs join kill let limit link ln local log logname \
    logout ls mapfile md5sum mkdir mkfifo mknod mktemp mv nice nl noglob nohup nproc numfmt od \
    paste pathchk pinky popd pr print printenv printf ptx pushd pushln pwd read readarray \
    readlink readonly realpath rehash return rm rmdir runcon sched select seq set setcap setopt \
    sha1sum sha224sum sha256sum sha384sum sha512sum shift shopt shred shuf sleep sort source \
    split stat stdbuf stty sudo sum suspend sync tac tail tee test then time timeout times touch \
    tr trap truncate tsort tty ttyctl type typeset ulimit umask unalias uname unexpand \
    unfunction unhash uniq unlimit unlink unset unsetopt until uptime users vared vdir wait wc \
    whence where which while who whoami yes zcompile zformat zftp zle zmodload zparseopts zprof \
    zpty zregexparse zsocket zstyle ztcp";

pub(super) const C_KEYWORDS: &str = "\
    _Alignas _Alignof _Atomic _Generic _Noreturn _Pragma _Static_assert _Thread_local abort abs \
    acos alignas alignof array asin asm atan atan2 auto auto_ptr bitset break calloc case ceil \
    cerr cin clog continue cos cosh cout default deque do else endl enum exit exp extern fabs \
    floor fmod for fortran fprintf fputs free frexp fscanf future goto if initializer_list \
    inline isalnum isalpha iscntrl isdigit isgraph islower isprint ispunct isspace istringstream \
    isupper isxdigit labs ldexp list log log10 make_pair malloc map memchr memcmp memcpy memset \
    modf multimap multiset noreturn ostringstream pair pow printf priority_queue putchar puts \
    queue realloc register restrict return scanf set shared_ptr sin sinh sizeof snprintf sprintf \
    sqrt sscanf stack static_assert std stderr stdin stdout strcat strchr strcmp strcpy strcspn \
    string stringstream strlen strncat strncmp strncpy strpbrk strrchr strspn strstr struct \
    switch tan tanh terminate thread_local tolower toupper typedef typeof typeof_unqual union \
    unique_ptr unordered_map unordered_multimap unordered_multiset unordered_set vector vfprintf \
    volatile vprintf vsprintf while wstring";

pub(super) const C_TYPES: &str = "\
    _BitInt _Bool _Complex _Decimal128 _Decimal128x _Decimal32 _Decimal64 _Decimal64x _Decimal96 \
    _Float128 _Float128x _Float16 _Float32 _Float32x _Float64 _Float64x _Imaginary bool char \
    complex const constexpr double float imaginary int long short signed static unsigned void";

pub(super) const CPP_KEYWORDS: &str = "\
    _Pragma alignas alignof and and_eq asm atomic_cancel atomic_commit atomic_noexcept auto \
    bitand bitor break case catch class co_await co_return co_yield compl concept const_cast \
    consteval constexpr constinit continue decltype default delete do dynamic_cast else enum \
    explicit export extern final for friend goto if import inline module mutable namespace new \
    noexcept not not_eq operator or or_eq override private protected public reflexpr register \
    reinterpret_cast requires return sizeof static_assert static_cast struct switch synchronized \
    template this thread_local throw transaction_safe transaction_safe_dynamic try typedef \
    typeid typename union using virtual volatile while xor xor_eq";

pub(super) const CPP_TYPES: &str = "\
    bool char char16_t char32_t char8_t const double float int long short signed static unsigned \
    void wchar_t";

pub(super) const CSHARP_KEYWORDS: &str = "\
    abstract add alias and args as ascending async await base bool break by byte case catch char \
    class const continue decimal delegate descending do double dynamic else enum equals event \
    explicit extern file finally fixed float for foreach from get global goto group if implicit \
    in init int interface internal into is join let lock long nameof namespace new nint not \
    notnull nuint object on operator or orderby out override params partial private protected \
    public readonly record ref remove required return sbyte scoped sealed select set short \
    sizeof stackalloc static string struct switch this throw try typeof uint ulong unchecked \
    unmanaged unsafe ushort using value var virtual void volatile when where while with yield";

pub(super) const GO_KEYWORDS: &str = "\
    append break cap case chan close complex const continue copy default defer delete else \
    fallthrough for func go goto if imag import interface len make map new package panic print \
    println range real recover return select struct switch type var";

pub(super) const GO_TYPES: &str = "\
    bool byte complex128 complex64 error float32 float64 int int16 int32 int64 int8 rune string \
    uint uint16 uint32 uint64 uint8 uintptr";

pub(super) const JAVA_KEYWORDS: &str = "\
    abstract assert break case catch class const continue default do else enum exports extends \
    final finally for goto if implements import instanceof interface module native new package \
    permits private protected public requires return sealed static strictfp super switch \
    synchronized this throw throws transient try var void volatile when while yield";

pub(super) const JAVA_TYPES: &str = "\
    boolean byte char double float int long short";

pub(super) const JS_KEYWORDS: &str = "\
    as async await break case catch class clearInterval clearTimeout const continue debugger \
    decodeURI decodeURIComponent default delete do else encodeURI encodeURIComponent escape eval \
    export exports extends finally for from function if import in instanceof isFinite isNaN let \
    new of parseFloat parseInt require return setInterval setTimeout static switch throw try \
    typeof unescape using var void while with yield";

// what TypeScript adds to them
pub(super) const TS_KEYWORDS: &str = "\
    abstract any asserts bigint boolean declare enum implements infer interface is keyof \
    namespace never number object override private protected public readonly satisfies string \
    symbol type unknown";

pub(super) const KOTLIN_KEYWORDS: &str = "\
    Boolean Byte Char Double Float Int Long Nothing Short Unit Void abstract actual annotation \
    as break by catch class companion const constructor continue crossinline data do dynamic \
    else enum expect external final finally for fun get if import in infix init inline inner \
    interface internal is lateinit noinline object open operator out override package private \
    protected public reified return sealed set super suspend tailrec this throw trait try \
    typealias val var vararg when where while";

pub(super) const LUA_KEYWORDS: &str = "\
    _ENV _G _VERSION __add __call __concat __div __eq __gc __index __le __len __lt __metatable \
    __mod __mode __mul __newindex __pow __sub __tostring __unm abs acos and arg asin assert atan \
    atan2 break byte ceil char clock close collectgarbage concat config coroutine cos cosh cpath \
    create date debug deg difftime do dofile dump else elseif end error execute exit exp find \
    floor flush fmod for foreach foreachi format frexp getenv getfenv gethook getinfo getlocal \
    getmetatable getn getregistry getupvalue gfind global gmatch goto gsub huge if in input \
    insert io ipairs ldexp len lines load loaded loaders loadfile loadlib loadstring local log \
    log10 lower match math max maxn min mod modf module next not open or os output package pairs \
    path pcall pi popen pow preload print rad random randomseed rawequal rawget rawset read \
    remove rename rep repeat require resume return reverse running seeall select self setfenv \
    sethook setlocal setlocale setmetatable setn setupvalue sin sinh sort sqrt status stderr \
    stdin stdout string sub table tan tanh then time tmpfile tmpname tonumber tostring traceback \
    type unpack until upper while wrap write xpcall yield";

pub(super) const PHP_KEYWORDS: &str = "\
    __CLASS__ __COMPILER_HALT_OFFSET__ __DIR__ __FILE__ __FUNCTION__ __LINE__ __METHOD__ \
    __NAMESPACE__ __TRAIT__ abstract and array as binary bool boolean break callable case catch \
    class clone const continue declare default die do double echo else elseif empty enddeclare \
    endfor endforeach endif endswitch endwhile enum eval exit extends final finally float fn for \
    foreach from function global goto if implements include include_once instanceof insteadof \
    int integer interface isset iterable list match mixed namespace never new object or parent \
    print private protected public readonly real require require_once return self static \
    stdClass string switch throw trait try unset use var void while xor yield";

pub(super) const PYTHON_KEYWORDS: &str = "\
    __import__ abs aiter all and anext any as ascii assert async await bin bool break breakpoint \
    bytearray bytes callable case chr class classmethod compile complex continue def del delattr \
    dict dir divmod elif else enumerate eval except exec filter finally float for format from \
    frozendict frozenset getattr global globals hasattr hash help hex id if import in input int \
    is isinstance issubclass iter lambda lazy len list locals map match max memoryview min next \
    nonlocal not object oct open or ord pass pow print property raise range repr return reversed \
    round sentinel set setattr slice sorted staticmethod str sum super try tuple type vars while \
    with yield zip";

pub(super) const PYTHON_TYPES: &str = "\
    Any Callable Coroutine Dict Generic List Literal Optional Sequence Set Tuple Type Union";

pub(super) const RUBY_KEYWORDS: &str = "\
    BEGIN END alias and attr_accessor attr_reader attr_writer begin break case class \
    define_method defined do else elsif end ensure extend for if in include lambda module \
    module_function next not or prepend private private_constant proc protected public raise \
    redo require rescue retry return then throw undef unless until when while yield";

pub(super) const RUST_KEYWORDS: &str = "\
    AsMut AsRef Clone Copy Debug Default DoubleEndedIterator Drop Eq ExactSizeIterator Extend Fn \
    FnMut FnOnce From Into IntoIterator Iterator Ord PartialEq PartialOrd Self Send Sized \
    SliceConcatExt Sync ToOwned ToString abstract as assert! assert_eq! assert_ne! async await \
    become bitflags! box break bytes! cfg! col! concat! concat_idents! const continue crate \
    debug_assert! debug_assert_eq! debug_assert_ne! do dyn else enum env! eprintln! extern file! \
    final fn for format! format_args! if impl in include_bytes! include_str! let line! \
    local_data_key! loop macro macro_rules! match mod module_path! move mut option_env! override \
    panic! print! println! priv pub raw ref return select! self static stringify! struct super \
    trait try try! type typeof unimplemented! union unreachable! unsafe unsized use vec! virtual \
    where while write! writeln! yield";

pub(super) const RUST_TYPES: &str = "\
    Box Option Result String Vec bool char f128 f16 f32 f64 i128 i16 i32 i64 i8 isize str u128 \
    u16 u32 u64 u8 usize";

pub(super) const SQL_KEYWORDS: &str = "\
    add all allocate alter and any are array array_max_cardinality as asc asensitive asymmetric \
    at atomic authorization begin begin_frame begin_partition between both by call called \
    cardinality cascaded case char_length character_length check classifier close collate \
    collation collect column commit condition connect constraint contains convert copy \
    corresponding create cross cube current current_catalog current_date \
    current_default_transform_group current_path current_role current_row current_schema \
    current_time current_timestamp current_transform_group_for_type current_user cursor cycle \
    day deallocate declare default define delete desc describe deterministic disconnect distinct \
    double drop dynamic each else empty end end-exec end_frame end_partition equals escape every \
    except exec execute exists external fetch filter final first for foreign frame_row free from \
    full function fusion get global grant group grouping groups having hold hour identity if in \
    indicator initial inner inout insensitive insert intersect intersection into is join \
    language large last lateral leading left like like_regex limit local localtime \
    localtimestamp match match_number match_recognize matches member merge method minute \
    modifies module month multiset natural new no none normalize not null occurrences_regex \
    octet_length of offset old omit on one only open or order out outer over overlaps overlay \
    parameter partition pattern per percent period portion precedes prepare primary procedure \
    ptf range reads recursive ref references referencing release result return returning returns \
    revoke right rollback rollup rows running savepoint scope scroll search second seek select \
    sensitive session_user set show similar skip some specific specifictype sql sqlexception \
    sqlstate sqlwarning start static submultiset subset succeeds symmetric system system_time \
    system_user table tablesample then timezone_hour timezone_minute to trailing translation \
    trigger truncate uescape union unique update user using value values versioning view when \
    whenever where window with within without year";

pub(super) const SQL_TYPES: &str = "\
    bigint binary blob boolean char character clob date dec decfloat decimal float int integer \
    interval national nchar nclob numeric precision real row smallint time timestamp varbinary \
    varchar varying";

// coloured where they are called only
pub(super) const SQL_CALLED: &str = "\
    abs acos array_agg asin atan avg cast ceil ceiling coalesce corr cos cosh count covar_pop \
    covar_samp cume_dist dense_rank deref element exp extract first_value floor json_array \
    json_arrayagg json_exists json_object json_objectagg json_query json_table \
    json_table_primitive json_value lag last_value lead listagg ln log log10 lower max min mod \
    nth_value ntile nullif percent_rank percentile_cont percentile_disc position position_regex \
    power rank regr_avgx regr_avgy regr_count regr_intercept regr_r2 regr_slope regr_sxx \
    regr_sxy regr_syy row_number sin sinh sqrt stddev_pop stddev_samp substring substring_regex \
    sum tan tanh translate translate_regex treat trim trim_array unnest upper value_of var_pop \
    var_samp width_bucket";

pub(super) const SWIFT_KEYWORDS: &str = "\
    #colorLiteral #column #dsohandle #else #elseif #endif #error #file #fileID #fileLiteral \
    #filePath #function #if #imageLiteral #keyPath #line #selector #sourceLocation #warning Any \
    Self actor any as associatedtype async await borrowing break case catch class consume \
    consuming continue convenience copy default defer deinit didSet distributed do dynamic each \
    else enum extension fallthrough fileprivate final for func get guard if import in indirect \
    infix init inout internal is isolated lazy let macro mutating nonisolated nonmutating open \
    operator optional override package postfix precedencegroup prefix private protocol public \
    repeat required rethrows return self set some static struct subscript super switch throw \
    throws try typealias unowned var weak where while willSet";

// coloured where they are called only
pub(super) const SWIFT_CALLED: &str = "\
    abs all any assert assertionFailure debugPrint dump fatalError getVaList \
    isKnownUniquelyReferenced max min numericCast pointwiseMax pointwiseMin precondition \
    preconditionFailure print readLine repeatElement sequence stride swap \
    swift_unboxFromSwiftValueWithType transcode type unsafeBitCast unsafeDowncast \
    withExtendedLifetime withUnsafeMutablePointer withUnsafePointer withVaList \
    withoutActuallyEscaping zip";

// the ones the language itself knows, written after `@`
pub(super) const SWIFT_ATTRIBUTES: &str = "\
    GKInspectable IBAction IBDesignable IBInspectable IBOutlet IBSegueAction NSApplicationMain \
    NSCopying NSManaged Sendable UIApplicationMain attached autoclosure available convention \
    discardableResult dynamicCallable dynamicMemberLookup escaping freestanding frozen inlinable \
    main nonobjc objc objcMembers propertyWrapper requires_stored_property_inits resultBuilder \
    testable unchecked unknown usableFromInline warn_unqualified_access";

pub(super) const POWERSHELL_KEYWORDS: &str = "\
    ac asnp begin break cat catch cd cfs chdir class clc clear clhy cli clp cls clv cnsn compare \
    continue copy cp cpi cpp curl cvpa data dbp del diff dir dnsn do dynamicparam ebp echo else \
    elseif end enum epal epcsv epsn erase etsn exit exsn fc fhx filter finally fl for foreach ft \
    function fw gal gbp gc gcb gci gcm gcs gdr gerr ghy gi gin gjb gl gm gmo gp gps gpv group \
    gsn gsnp gsv gtz gu gv gwmi h hidden history icm iex if ihy ii in ipal ipcsv ipmo ipsn irm \
    ise iwmi iwr kill lp ls man md measure mi mount move mp mv nal ndr ni nmo npssc nsn nv ogv \
    oh param parameter popd process ps pushd pwd r rbp rcjb rcsn rd rdr ren return ri rjb rm \
    rmdir rmo rni rnp rp rsn rsnp rujb rv rvpa rwmi sajb sal saps sasv sbp sc scb select set \
    shcm si sl sleep sls sort sp spjb spps spsv start static stz sujb sv switch swmi tee throw \
    trap trcm try type until using wget where while wjb write";

// the types with a colour of their own, the others are names
pub(super) const POWERSHELL_TYPES: &str = "\
    array bool byte char datetime decimal double hashtable int long single string void xml";

// what the name of a command starts with
pub(super) const POWERSHELL_VERBS: &str = "\
    add approve assert backup block build checkpoint clear close compare complete compress \
    confirm connect convert convertfrom convertto copy debug deny deploy disable disconnect \
    dismount edit enable enter exit expand export find foreach format get grant group hide \
    import initialize install invoke join limit lock measure merge mount move new open optimize \
    out ping pop protect publish push read receive redo register remove rename repair request \
    reset resize resolve restart restore resume revoke save search select send set show skip \
    sort split start step stop submit suspend switch sync tee test trace unblock undo uninstall \
    unlock unprotect unpublish unregister update use wait watch where write";
