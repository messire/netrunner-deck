//! Windows: every program runs in an AppContainer of its bot inside a job
//! object. The container opens nothing of the user's: Windows itself and
//! Program Files are readable, everything else only where an entry in its
//! access list names the container. Those entries are what `open` writes: the
//! package and `read` for reading, the bot's own folder for writing. The
//! container's name comes from the bot's folder *and* what it may read, so
//! an entry for a right that was taken away names nobody any more.
//! No capability, no network; this machine itself (loopback) is never reached.

use super::*;
use crate::run::{canonical, on_path};
use std::ffi::{c_void, OsStr};
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::sync::{Mutex, MutexGuard};

use windows_sys::Win32::Foundation::{
    LocalFree, SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSidToSidW, GetNamedSecurityInfoW, SetEntriesInAclW, SetNamedSecurityInfoW,
    EXPLICIT_ACCESS_W, GRANT_ACCESS, NO_MULTIPLE_TRUSTEE, SE_FILE_OBJECT, TRUSTEE_IS_SID,
    TRUSTEE_IS_UNKNOWN, TRUSTEE_W,
};
use windows_sys::Win32::Security::Isolation::{
    CreateAppContainerProfile, DeleteAppContainerProfile, DeriveAppContainerSidFromAppContainerName,
};
use windows_sys::Win32::Security::{
    EqualSid, FreeSid, GetAce, ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, DACL_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR, PSID, SECURITY_CAPABILITIES, SID_AND_ATTRIBUTES,
};
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Threading::*;

const READ: u32 = 0x0012_00A9; // read and execute
const MODIFY: u32 = 0x0013_01BF;
const INHERITED_BY_ALL_BELOW: u32 = 3;
/// `HRESULT_FROM_WIN32(ERROR_ALREADY_EXISTS)`
const ALREADY_THERE: i32 = 0x8007_00B7_u32 as i32;
const PROFILES: &str = "containers";
const INTERNET: &str = "S-1-15-3-1";
const LOCAL_NETWORK: &str = "S-1-15-3-3";
/// A capability of Deck's own, held by every bot: an interpreter that sits in
/// the user's folders is opened to it once, not once a bot.
const INTERPRETERS: &str =
    "S-1-15-3-1024-1145389899-1112495956-1398031699-1129270867-1414877523-1380930117-1296389185-1162037572";

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}

fn last(what: &str) -> String {
    format!("{what}: {}", io::Error::last_os_error())
}

fn code(what: &str, code: u32) -> Result<(), String> {
    if code == 0 {
        Ok(())
    } else {
        Err(format!(
            "{what}: {}",
            io::Error::from_raw_os_error(code as i32)
        ))
    }
}

/// One change of access lists and containers at a time.
fn one() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

/// A SID and how it is given back.
struct Sid {
    at: PSID,
    container: bool,
}

impl Sid {
    fn named(text: &str) -> Result<Sid, String> {
        let mut at = null_mut();
        // SAFETY: a terminated string and a place for the pointer.
        if unsafe { ConvertStringSidToSidW(wide(text).as_ptr(), &mut at) } == 0 {
            return Err(last("SID"));
        }
        Ok(Sid {
            at,
            container: false,
        })
    }

    fn container(data: &Path, read: &[String]) -> Result<Sid, String> {
        let _one = one();
        let mut name = String::from("deck.bot.");
        for salt in 0..2u8 {
            let mut h = std::hash::DefaultHasher::new();
            (salt, data, read).hash(&mut h);
            name.push_str(&format!("{:016x}", h.finish()));
        }
        // Kept next to the bot's folder, so that `forget` finds them all.
        let list = data.with_file_name(PROFILES);
        let known = std::fs::read_to_string(&list).unwrap_or_default();
        if !known.lines().any(|l| l == name) {
            std::fs::write(&list, format!("{known}{name}\n"))
                .map_err(|e| format!("{}: {e}", list.display()))?;
        }
        let (mut at, name) = (null_mut(), wide(name));
        let about = wide("A bot of Netrunner Deck");
        // SAFETY: terminated strings (the name is shorter than the 64 it may have), a place for the SID.
        let mut hr = unsafe {
            CreateAppContainerProfile(
                name.as_ptr(),
                about.as_ptr(),
                about.as_ptr(),
                null(),
                0,
                &mut at,
            )
        };
        if hr == ALREADY_THERE {
            // SAFETY: as above.
            hr = unsafe { DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut at) };
        }
        if hr < 0 {
            return Err(format!(
                "AppContainer: {}",
                io::Error::from_raw_os_error(hr)
            ));
        }
        Ok(Sid {
            at,
            container: true,
        })
    }
}

impl Drop for Sid {
    fn drop(&mut self) {
        // SAFETY: each kind goes back the way its maker asks for.
        unsafe {
            if self.container {
                FreeSid(self.at);
            } else {
                LocalFree(self.at);
            }
        }
    }
}

/// Memory that Windows gave with `LocalAlloc`.
struct Local(*mut c_void);
impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: only ever such a pointer, or null.
        unsafe { LocalFree(self.0) };
    }
}

/// `path` and all below it: `rights` for `sid`. Nothing is done when they stand there already.
fn open(path: &Path, sid: &Sid, rights: u32) -> Result<(), String> {
    // Reading a list and writing it back must not cross with another bot's.
    let _one = one();
    let what = path.display().to_string();
    let name = wide(path);
    let (mut acl, mut descriptor): (*mut ACL, PSECURITY_DESCRIPTOR) = (null_mut(), null_mut());
    // SAFETY: valid out-pointers; `acl` points into `descriptor`, which `_d` keeps.
    code(&what, unsafe {
        GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            &mut acl,
            null_mut(),
            &mut descriptor,
        )
    })?;
    let _d = Local(descriptor);
    if acl.is_null() {
        return Err(format!("{what} has no access list"));
    }
    // SAFETY: `GetAce` checks the index; an allowing entry holds its SID at `SidStart`.
    let stands = (0..unsafe { (*acl).AceCount } as u32).any(|i| unsafe {
        let mut ace: *mut c_void = null_mut();
        if GetAce(acl, i, &mut ace) == 0 || (*ace.cast::<ACE_HEADER>()).AceType != 0 {
            return false;
        }
        let ace = ace.cast::<ACCESS_ALLOWED_ACE>();
        (*ace).Mask & rights == rights && EqualSid((&raw mut (*ace).SidStart).cast(), sid.at) != 0
    });
    if stands {
        return Ok(());
    }
    let entry = EXPLICIT_ACCESS_W {
        grfAccessPermissions: rights,
        grfAccessMode: GRANT_ACCESS,
        grfInheritance: if path.is_dir() {
            INHERITED_BY_ALL_BELOW
        } else {
            0
        },
        Trustee: TRUSTEE_W {
            pMultipleTrustee: null_mut(),
            MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_UNKNOWN,
            ptstrName: sid.at.cast(),
        },
    };
    let mut new: *mut ACL = null_mut();
    // SAFETY: one entry, the old list, a place for the new one.
    code(&what, unsafe { SetEntriesInAclW(1, &entry, acl, &mut new) })?;
    let _n = Local(new.cast());
    // SAFETY: `new` is a whole list; the call hands it on to everything below.
    code(&format!("{what} cannot be opened to the bot"), unsafe {
        SetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            new,
            null_mut(),
        )
    })
}

/// Lets the bots read the program itself (`exe`, really at `real`), when it is
/// not where they may read anyway. Only a program from the user's `PATH`: a bot
/// must not open a folder to all bots by naming a program in it.
fn open_program(
    exe: &Path,
    real: &Path,
    package: &Path,
    walls: &Walls,
    sid: &Sid,
) -> Result<(), String> {
    let holds = |dir: &Path| canonical(dir).is_ok_and(|d| real.starts_with(d));
    let system = ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)"];
    if holds(package)
        || walls.read.iter().any(|p| holds(Path::new(p)))
        || system
            .iter()
            .filter_map(std::env::var_os)
            .any(|d| holds(Path::new(&d)))
    {
        return Ok(());
    }
    on_path(exe)?;
    let dir = real.parent().ok_or("the program has no folder")?;
    let holds_home = std::env::var_os("USERPROFILE")
        .and_then(|h| canonical(Path::new(&h)).ok())
        .is_some_and(|h| h.starts_with(dir));
    if holds_home || dir.parent().is_none() {
        return Err(format!(
            "{} lies among the user's own files: it needs a folder of its own",
            exe.display()
        ));
    }
    open(dir, sid, READ)
}

pub fn support() -> Result<&'static str, String> {
    Ok("AppContainer")
}

/// One argument the way every Windows program takes its command line apart.
fn quoted(arg: &OsStr, line: &mut Vec<u16>) {
    let (quote, slash) = (b'"' as u16, b'\\' as u16);
    line.push(quote);
    let mut slashes = 0;
    for c in arg.encode_wide() {
        if c == slash {
            slashes += 1;
        } else {
            if c == quote {
                line.extend(std::iter::repeat_n(slash, slashes + 1));
            }
            slashes = 0;
        }
        line.push(c);
    }
    line.extend(std::iter::repeat_n(slash, slashes));
    line.push(quote);
}

struct Attributes(Vec<usize>);

impl Attributes {
    fn new(count: u32) -> Result<Attributes, String> {
        let mut size = 0;
        // SAFETY: the first call only says how much room is needed.
        unsafe { InitializeProcThreadAttributeList(null_mut(), count, 0, &mut size) };
        let mut room = vec![0usize; size.div_ceil(size_of::<usize>())];
        // SAFETY: `room` is as large as it asked for.
        if unsafe {
            InitializeProcThreadAttributeList(room.as_mut_ptr().cast(), count, 0, &mut size)
        } == 0
        {
            return Err(last("process attributes"));
        }
        Ok(Attributes(room))
    }

    /// `value` must live until the process has started.
    fn set<T: ?Sized>(&mut self, which: u32, value: &T) -> Result<(), String> {
        // SAFETY: the list is initialised, the value as long as said.
        if unsafe {
            UpdateProcThreadAttribute(
                self.0.as_mut_ptr().cast(),
                0,
                which as usize,
                (value as *const T).cast(),
                size_of_val(value),
                null_mut(),
                null(),
            )
        } == 0
        {
            return Err(last("process attributes"));
        }
        Ok(())
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: initialised in `new`.
        unsafe { DeleteProcThreadAttributeList(self.0.as_mut_ptr().cast()) };
    }
}

/// A job that ends everything in it when its last handle closes: also when this node dies.
fn job(walls: &Walls) -> Result<OwnedHandle, String> {
    // SAFETY: a nameless job; the handle is ours from here on.
    let job = unsafe { CreateJobObjectW(null(), null()) };
    if job.is_null() {
        return Err(last("job object"));
    }
    // SAFETY: a fresh handle nobody else owns.
    let owned = unsafe { OwnedHandle::from_raw_handle(job) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
        | JOB_OBJECT_LIMIT_PROCESS_MEMORY
        | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
    limits.BasicLimitInformation.ActiveProcessLimit = walls.processes.max(1);
    limits.ProcessMemoryLimit = (walls.memory_mb as usize) << 20;
    let screen = JOBOBJECT_BASIC_UI_RESTRICTIONS {
        UIRestrictionsClass: JOB_OBJECT_UILIMIT_HANDLES
            | JOB_OBJECT_UILIMIT_READCLIPBOARD
            | JOB_OBJECT_UILIMIT_WRITECLIPBOARD
            | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
            | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
            | JOB_OBJECT_UILIMIT_GLOBALATOMS
            | JOB_OBJECT_UILIMIT_DESKTOP
            | JOB_OBJECT_UILIMIT_EXITWINDOWS,
    };
    // SAFETY: each class with its own structure and that structure's size.
    let ok = unsafe {
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        ) != 0
            && SetInformationJobObject(
                job,
                JobObjectBasicUIRestrictions,
                (&raw const screen).cast(),
                size_of_val(&screen) as u32,
            ) != 0
    };
    if !ok {
        return Err(last("job object"));
    }
    Ok(owned)
}

fn inherit(h: &impl AsRawHandle) -> Result<HANDLE, String> {
    let h = h.as_raw_handle();
    // SAFETY: a live handle.
    if unsafe { SetHandleInformation(h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0 {
        return Err(last("pipe"));
    }
    Ok(h)
}

pub struct Child {
    process: OwnedHandle,
    job: OwnedHandle,
}

pub fn spawn(
    command: &mut Command,
    walls: &Walls,
    exe: &Path,
    package: &Path,
    data: &Path,
) -> Result<(Child, Pipes), String> {
    let real = canonical(exe).map_err(|e| format!("{}: {e}", exe.display()))?;
    if !real
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
    {
        return Err(format!("{} is not an .exe", exe.display()));
    }
    let container = Sid::container(data, &walls.read)?;
    let interpreters = Sid::named(INTERPRETERS)?;
    open(package, &container, READ)?;
    open(data, &container, MODIFY)?;
    for path in &walls.read {
        open(Path::new(path), &container, READ)?;
    }
    open_program(exe, &real, package, walls, &interpreters)?;

    let mut held = vec![interpreters];
    if walls.network {
        held.push(Sid::named(INTERNET)?);
        held.push(Sid::named(LOCAL_NETWORK)?);
    }
    let mut capabilities: Vec<SID_AND_ATTRIBUTES> = held
        .iter()
        .map(|s| SID_AND_ATTRIBUTES {
            Sid: s.at,
            Attributes: 4, // SE_GROUP_ENABLED
        })
        .collect();
    let security = SECURITY_CAPABILITIES {
        AppContainerSid: container.at,
        Capabilities: capabilities.as_mut_ptr(),
        CapabilityCount: capabilities.len() as u32,
        Reserved: 0,
    };
    let job = job(walls)?;
    let pipe = || io::pipe().map_err(|e| format!("pipe: {e}"));
    let ((in_r, in_w), (out_r, out_w), (err_r, err_w)) = (pipe()?, pipe()?, pipe()?);
    let handles = [inherit(&in_r)?, inherit(&out_w)?, inherit(&err_w)?];
    let jobs = [job.as_raw_handle()];
    let mut attributes = Attributes::new(3)?;
    attributes.set(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &security)?;
    attributes.set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &handles)?;
    attributes.set(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs)?;

    let mut line = Vec::new();
    quoted(real.as_os_str(), &mut line);
    for arg in command.get_args() {
        line.push(b' ' as u16);
        quoted(arg, &mut line);
    }
    line.push(0);
    let mut vars: Vec<(String, Vec<u16>)> = command
        .get_envs()
        .filter_map(|(k, v)| {
            let mut both = k.to_os_string();
            both.push("=");
            both.push(v?);
            Some((k.to_string_lossy().to_uppercase(), wide(both)))
        })
        .collect();
    // Windows wants them in this order.
    vars.sort();
    let mut env: Vec<u16> = vars.into_iter().flat_map(|(_, v)| v).collect();
    env.push(0);

    let mut start = STARTUPINFOEXW::default();
    start.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    start.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    start.StartupInfo.hStdInput = handles[0];
    start.StartupInfo.hStdOutput = handles[1];
    start.StartupInfo.hStdError = handles[2];
    start.lpAttributeList = attributes.0.as_mut_ptr().cast();
    let mut info = PROCESS_INFORMATION::default();
    // SAFETY: terminated strings, an environment that ends in an empty one, and
    // attributes whose values are alive above.
    let ok = unsafe {
        CreateProcessW(
            wide(&real).as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            1,
            CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT,
            env.as_ptr().cast(),
            wide(package).as_ptr(),
            &start.StartupInfo,
            &mut info,
        )
    };
    if ok == 0 {
        return Err(last(&real.display().to_string()));
    }
    // SAFETY: two fresh handles; the thread's is not needed.
    let process = unsafe {
        drop(OwnedHandle::from_raw_handle(info.hThread));
        OwnedHandle::from_raw_handle(info.hProcess)
    };
    Ok((
        Child { process, job },
        Pipes {
            input: Box::new(File::from(OwnedHandle::from(in_w))),
            output: Box::new(File::from(OwnedHandle::from(out_r))),
            errors: Box::new(File::from(OwnedHandle::from(err_r))),
        },
    ))
}

impl Child {
    pub fn try_wait(&mut self) -> io::Result<Option<Option<i32>>> {
        // SAFETY: a live process handle.
        unsafe {
            if WaitForSingleObject(self.process.as_raw_handle(), 0) != WAIT_OBJECT_0 {
                return Ok(None);
            }
            let mut code = 0;
            if GetExitCodeProcess(self.process.as_raw_handle(), &mut code) == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Some(Some(code as i32)))
        }
    }

    /// Windows has no way to ask a program without a window.
    pub fn ask(&self) -> bool {
        false
    }

    pub fn end(&mut self) {
        // SAFETY: live handles; everything the program started is in the job.
        unsafe {
            TerminateJobObject(self.job.as_raw_handle(), 1);
            WaitForSingleObject(self.process.as_raw_handle(), 5000);
        }
    }
}

/// The job ends with this process: nothing outlives it.
pub fn sweep(_: &str) {}

/// Takes the containers of the bot in `dir` out of Windows again.
pub fn forget(dir: &Path) {
    let _one = one();
    for name in std::fs::read_to_string(dir.join(PROFILES))
        .unwrap_or_default()
        .lines()
    {
        // SAFETY: a terminated string.
        unsafe { DeleteAppContainerProfile(wide(name).as_ptr()) };
    }
}
