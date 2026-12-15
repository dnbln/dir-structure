use std::path::Path;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use dir_structure::prelude::*;
use dir_structure::traits::async_vfs::VfsAsync;
use dir_structure::traits::async_vfs::WriteSupportingVfsAsync;
use dir_structure::vfs::tokio_fs_vfs::TokioFsVfs;
use dir_structure_tools::clean_dir::CleanDir;
use dir_structure_tools::dir_children::DirChild;
use dir_structure_tools::dir_children::DirChildren;
use dir_structure_tools::versioned::Versioned;
use dir_structure_tools::versioned::VersionedString;

fn test_dir(name: &str) -> PathBuf {
    let p = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("dir-structure-tests")
        .join(name);

    if p.exists() {
        std::fs::remove_dir_all(&p).unwrap();
    }
    std::fs::create_dir_all(&p).unwrap();

    p
}

macro_rules! read_test {
    ($name:ident, {$($it:item)*}, $(($setup_path:expr => $setup_expr:expr)),*; t: $read_ty:ty, $end_expr:expr) => {
        #[tokio::test]
        async fn $name() {
            $($it)*

            let p = test_dir(stringify!($name));
            let d = p.join("dir");
            std::fs::create_dir_all(d.clone()).unwrap();
            $(
                let setup_path = d.join($setup_path);
                if let Some(parent) = setup_path.parent() {
                    std::fs::create_dir_all(parent).unwrap();
                }
                std::fs::write(setup_path, $setup_expr).unwrap();
            )*
            let dir = TokioFsVfs.read_typed_async::<$read_ty>(d.clone()).await.unwrap();
            assert_eq!(dir, $end_expr);
        }
    };
}

macro_rules! write_test {
    ($name:ident, {$($it:item)*}, $(($check_path:expr => $check_expr:expr)),*; t: $write_ty:ty, $start_expr:expr) => {
        #[tokio::test]
        async fn $name() {
            $($it)*

            let p = test_dir(stringify!($name));
            let d = p.join("dir");
            TokioFsVfs.write_typed_async_ref(d.clone(), &$start_expr).await.unwrap();
            $(
                let check_path = d.join($check_path);
                let content = std::fs::read(check_path).unwrap();
                assert_eq!(content, $check_expr);
            )*
        }
    };
}

mod fmt_wrapper;
mod simple;

#[tokio::test]
async fn deferred_read() {
    #[derive(dir_structure::DirStructureAsync)]
    struct Dir<'vfs, Vfs: VfsCore> {
        #[dir_structure(path = "f1.txt")]
        f: dir_structure_tools::deferred_read::DeferredRead<'vfs, String, Vfs>,
    }

    let p = test_dir("deferred_read");
    let d = p.join("dir");
    std::fs::create_dir_all(d.clone()).unwrap();
    let r = TokioFsVfs.read_typed_async::<Dir<_>>(d.clone()).await;
    assert!(r.is_ok());
    let dir = r.unwrap();
    assert!(dir.f.perform_read_async().await.is_err());
    std::fs::write(d.join("f1.txt"), "f1").unwrap();
    assert_eq!(dir.f.perform_read_async().await.unwrap(), "f1");
}

/// `DeferredReadOrOwn` writes through `WriteToAsyncRef` in both `Deferred` and `Own` states.
#[tokio::test]
async fn deferred_read_or_own_write_to_async_ref() {
    use dir_structure_tools::deferred_read::DeferredRead;
    use dir_structure_tools::deferred_read_or_own::DeferredReadOrOwn;
    use std::fs;

    let p = test_dir("deferred_read_or_own_write_to_async_ref");
    let d = p.join("dir");
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("f1.txt"), "f1").unwrap();

    let vfs = TokioFsVfs;

    let deferred = DeferredReadOrOwn::<String, TokioFsVfs>::Deferred(
        DeferredRead::read_from_async(d.join("f1.txt"), Pin::new(&vfs))
            .await
            .unwrap(),
    );
    deferred
        .write_to_async_ref(d.join("out1.txt"), Pin::new(&vfs))
        .await
        .unwrap();
    assert_eq!(fs::read_to_string(d.join("out1.txt")).unwrap(), "f1");

    DeferredReadOrOwn::<String, TokioFsVfs>::Own("f2".to_owned())
        .write_to_async_ref(d.join("out2.txt"), Pin::new(&vfs))
        .await
        .unwrap();
    assert_eq!(fs::read_to_string(d.join("out2.txt")).unwrap(), "f2");
}

/// `()` writes as a no-op through `WriteToAsyncRef`, so `DirChildren<(), _>` can be
/// used as a placeholder entry type that satisfies the write bound without real data.
#[tokio::test]
async fn unit_write_to_async_ref_is_no_op() {
    use dir_structure::traits::vfs::VfsCore;
    use dir_structure_tools::NoFilter;

    let vfs = TokioFsVfs;

    let p = test_dir("unit_write_to_async_ref_is_no_op");
    ().write_to_async_ref(p.join("noop.txt"), Pin::new(&vfs))
        .await
        .unwrap();
    assert!(!p.join("noop.txt").exists());

    let skeleton: DirChildren<(), NoFilter, <TokioFsVfs as VfsCore>::Path> = DirChildren::default();
    skeleton
        .write_to_async_ref(p.join("dir"), Pin::new(&vfs))
        .await
        .unwrap();
}

#[tokio::test]
async fn read_all_directory_files() {
    #[derive(dir_structure::DirStructureAsync)]
    struct Dir {
        subdir: DirChildren<String>,
    }

    let p = test_dir("read_all_directory_files");
    let d = p.join("dir");
    let subdir = d.join("subdir");
    std::fs::create_dir_all(&subdir).unwrap();
    std::fs::write(subdir.join("f1.txt"), "f1").unwrap();
    std::fs::write(subdir.join("f2.txt"), "f2").unwrap();
    std::fs::write(subdir.join("f3"), "f3").unwrap();
    let dir = TokioFsVfs.read_typed_async::<Dir>(d.clone()).await.unwrap();
    assert_eq!(dir.subdir.len(), 3);
    assert_eq!(dir.subdir.get_name("f1.txt").unwrap().value(), "f1");
    assert_eq!(dir.subdir.get_name("f2.txt").unwrap().value(), "f2");
    assert_eq!(dir.subdir.get_name("f3").unwrap().value(), "f3");
}

#[tokio::test]
async fn write_subdirectory_children() {
    #[derive(dir_structure::DirStructureAsync)]
    struct Dir {
        subdir: DirChildren<String>,
    }

    let p = test_dir("write_subdirectory_children");
    let d = p.join("dir");
    let subdir = d.join("subdir");
    TokioFsVfs
        .write_typed_async_ref(
            d.clone(),
            &Dir {
                subdir: DirChildren::with_children_from_iter([
                    DirChild::new("f1.txt", "f1".to_owned()),
                    DirChild::new("f2.txt", "f2".to_owned()),
                    DirChild::new("f3", "f3".to_owned()),
                ]),
            },
        )
        .await
        .unwrap();
    let mut len = 0;
    for file in subdir.read_dir().unwrap() {
        let file = file.unwrap();
        let name = file.file_name();
        let name_str = name.to_str().unwrap();
        let content = std::fs::read_to_string(file.path()).unwrap();
        let expected_content = match name_str {
            "f1.txt" => "f1",
            "f2.txt" => "f2",
            "f3" => "f3",
            name => panic!("Unexpected file {}", name),
        };
        assert_eq!(
            content, expected_content,
            "Unexpected content of {name_str}"
        );
        len += 1;
    }

    assert_eq!(len, 3, "Subdirectory should have 3 files");
}

#[tokio::test]
async fn parse_dirs_inner_with_self_path() {
    #[derive(dir_structure::DirStructureAsync)]
    struct Dir {
        #[dir_structure(path = self)]
        subdirs: DirChildren<InnerDir>,
    }

    #[derive(dir_structure::DirStructureAsync)]
    struct InnerDir {
        #[dir_structure(path = "f.txt")]
        f: String,
    }

    let p = test_dir("parse_dirs_inner_with_self_path");
    let d = p.join("dir");
    let subdir = d.join("subdir");
    std::fs::create_dir_all(&subdir).unwrap();
    std::fs::write(subdir.join("f.txt"), "f").unwrap();
    let dir = TokioFsVfs.read_typed_async::<Dir>(d.clone()).await.unwrap();
    assert_eq!(dir.subdirs.len(), 1);
    assert_eq!(dir.subdirs.get_name("subdir").unwrap().value().f, "f");
}

#[tokio::test]
async fn clean_dir_writer() {
    #[derive(dir_structure::DirStructureAsync)]
    struct Dir {
        #[dir_structure(path = "f1.txt")]
        f1: String,
        #[dir_structure(path = "f2.txt")]
        f2: String,
        f3: String,
    }

    let p = test_dir("clean_dir_writer");
    let d = p.join("dir");
    TokioFsVfs
        .write_typed_async_ref(
            d.clone(),
            &CleanDir(Dir {
                f1: "f1".to_owned(),
                f2: "f2".to_owned(),
                f3: "f3".to_owned(),
            }),
        )
        .await
        .unwrap();

    assert_eq!(std::fs::read_to_string(d.join("f1.txt")).unwrap(), "f1");
    assert_eq!(std::fs::read_to_string(d.join("f2.txt")).unwrap(), "f2");
    assert_eq!(std::fs::read_to_string(d.join("f3")).unwrap(), "f3");
    std::fs::write(d.join("f4"), "f4").unwrap();

    TokioFsVfs
        .write_typed_async_ref(
            d.clone(),
            &CleanDir(Dir {
                f1: "f1".to_owned(),
                f2: "f2".to_owned(),
                f3: "f3".to_owned(),
            }),
        )
        .await
        .unwrap();

    assert_eq!(std::fs::read_to_string(d.join("f1.txt")).unwrap(), "f1");
    assert_eq!(std::fs::read_to_string(d.join("f2.txt")).unwrap(), "f2");
    assert_eq!(std::fs::read_to_string(d.join("f3")).unwrap(), "f3");
    assert!(!d.join("f4").exists());
}

// #[tokio::test]
// async fn clean_dir_writer_newtype() {
//     #[derive(dir_structure::DirStructureAsync)]
//     struct Dir {
//         #[dir_structure(with_newtype = CleanDir<Subdir>)]
//         subdir: Subdir,
//     }

//     #[derive(dir_structure::DirStructureAsync)]
//     struct Subdir {
//         #[dir_structure(path = "f1.txt")]
//         f1: String,
//         #[dir_structure(path = "f2.txt")]
//         f2: String,
//         f3: String,
//     }

//     let p = test_dir("clean_dir_writer_newtype");
//     let d = p.join("dir");
//     TokioFsVfs
//         .write_typed_async_ref(
//             d.clone(),
//             &Dir {
//                 subdir: Subdir {
//                     f1: "f1".to_owned(),
//                     f2: "f2".to_owned(),
//                     f3: "f3".to_owned(),
//                 },
//             },
//         )
//         .await
//         .unwrap();

//     assert_eq!(
//         std::fs::read_to_string(d.join("subdir/f1.txt")).unwrap(),
//         "f1"
//     );
//     assert_eq!(
//         std::fs::read_to_string(d.join("subdir/f2.txt")).unwrap(),
//         "f2"
//     );
//     assert_eq!(std::fs::read_to_string(d.join("subdir/f3")).unwrap(), "f3");
//     std::fs::write(d.join("subdir/f4"), "f4").unwrap();

//     let dir = CleanDir(Dir {
//         subdir: Subdir {
//             f1: "f1".to_owned(),
//             f2: "f2".to_owned(),
//             f3: "f3".to_owned(),
//         },
//     });
//     dir.write_to_async_ref(d.clone(), Pin::new(&TokioFsVfs))
//         .await
//         .unwrap();

//     assert_eq!(
//         std::fs::read_to_string(d.join("subdir/f1.txt")).unwrap(),
//         "f1"
//     );
//     assert_eq!(
//         std::fs::read_to_string(d.join("subdir/f2.txt")).unwrap(),
//         "f2"
//     );
//     assert_eq!(std::fs::read_to_string(d.join("subdir/f3")).unwrap(), "f3");
//     assert!(!d.join("subdir/f4").exists());
// }

#[tokio::test]
async fn versioned_works() {
    #[derive(dir_structure::DirStructureAsync)]
    struct Dir<Vfs: VfsCore> {
        #[dir_structure(path = "f1.txt")]
        f1: VersionedString<Vfs::Path>,
    }

    let p = test_dir("versioned_works");

    let d = p.join("dir");
    std::fs::create_dir_all(d.clone()).unwrap();
    std::fs::write(d.join("f1.txt"), "f1").unwrap();

    let dir = TokioFsVfs
        .read_typed_async::<Dir<_>>(d.clone())
        .await
        .unwrap();
    assert_eq!(*dir.f1, "f1");

    TokioFsVfs
        .write_typed_async_ref(d.clone(), &dir)
        .await
        .unwrap();

    let mut dir = TokioFsVfs
        .read_typed_async::<Dir<_>>(d.clone())
        .await
        .unwrap();

    assert_eq!(*dir.f1, "f1");

    *dir.f1 = "f2".to_owned();

    TokioFsVfs
        .write_typed_async_ref(d.clone(), &dir)
        .await
        .unwrap();

    assert_eq!(std::fs::read_to_string(d.join("f1.txt")).unwrap(), "f2");
}

mod non_static_content {
    //! Regression tests: `Versioned` and `DirChildren` reads must accept
    //! content that borrows for the VFS lifetime.

    use std::pin::Pin;

    use dir_structure::error::VfsResult;
    use dir_structure::prelude::*;
    use dir_structure::traits::async_vfs::WriteSupportingVfsAsync;
    use dir_structure_tools::NoFilter;
    use dir_structure_tools::dir_children::DirChildren;
    use dir_structure_tools::versioned::Versioned;

    use super::TokioFsVfs;
    use super::test_dir;

    struct Borrowed<'a>(&'a ());

    impl<'a> ReadFromAsync<'a, TokioFsVfs> for Borrowed<'a> {
        type Future = Pin<Box<dyn Future<Output = VfsResult<Self, TokioFsVfs>> + Send + 'a>>;

        fn read_from_async(
            _path: <<TokioFsVfs as VfsCore>::Path as PathType>::OwnedPath,
            _vfs: Pin<&'a TokioFsVfs>,
        ) -> Self::Future {
            Box::pin(async move { Ok(Borrowed(&())) })
        }
    }

    async fn read_versioned<'a, Vfs, T>(
        path: <<Vfs as VfsCore>::Path as PathType>::OwnedPath,
        vfs: Pin<&'a Vfs>,
    ) -> Versioned<T, Vfs::Path>
    where
        Vfs: VfsAsync + 'a,
        T: ReadFromAsync<'a, Vfs> + Send + 'a,
        <<Vfs as VfsCore>::Path as PathType>::OwnedPath: std::fmt::Debug,
    {
        <Versioned<T, Vfs::Path> as ReadFromAsync<'a, Vfs>>::read_from_async(path, vfs)
            .await
            .unwrap()
    }

    async fn read_dir_children<'a, Vfs, T>(
        path: <<Vfs as VfsCore>::Path as PathType>::OwnedPath,
        vfs: Pin<&'a Vfs>,
    ) -> DirChildren<T, NoFilter, Vfs::Path>
    where
        Vfs: VfsAsync + 'a,
        T: ReadFromAsync<'a, Vfs> + Send + 'a,
        <<Vfs as VfsCore>::Path as PathType>::OwnedPath: std::fmt::Debug,
    {
        <DirChildren<T, NoFilter, Vfs::Path> as ReadFromAsync<'a, Vfs>>::read_from_async(path, vfs)
            .await
            .unwrap()
    }

    async fn write_versioned<'a, Vfs, T>(
        path: <<Vfs as VfsCore>::Path as PathType>::OwnedPath,
        vfs: Pin<&'a Vfs>,
        value: Versioned<T, Vfs::Path>,
    ) where
        Vfs: WriteSupportingVfsAsync + 'a,
        T: WriteToAsync<'a, Vfs> + Send + Sync + 'static,
        <T as WriteToAsync<'a, Vfs>>::Future: Future<Output = VfsResult<(), Vfs>> + Unpin,
        Vfs::Path: PartialEq,
        <<Vfs as VfsCore>::Path as PathType>::OwnedPath: std::fmt::Debug,
    {
        value.write_to_async(path, vfs).await.unwrap()
    }

    async fn write_versioned_ref<'a, Vfs, T>(
        path: <<Vfs as VfsCore>::Path as PathType>::OwnedPath,
        vfs: Pin<&'a Vfs>,
        value: &'a Versioned<T, Vfs::Path>,
    ) where
        Vfs: WriteSupportingVfsAsync + 'a,
        T: WriteToAsyncRef<'a, Vfs> + Send + Sync + 'static,
        Vfs::Path: PartialEq,
        <<Vfs as VfsCore>::Path as PathType>::OwnedPath: std::fmt::Debug,
    {
        value.write_to_async_ref(path, vfs).await.unwrap()
    }

    #[tokio::test]
    async fn versioned_reads_non_static_content() {
        let p = test_dir("versioned_reads_non_static_content");
        let d = p.join("dir");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("f1.txt"), "f1").unwrap();

        let vfs = TokioFsVfs;
        let versioned =
            read_versioned::<TokioFsVfs, Borrowed<'_>>(d.join("f1.txt"), Pin::new(&vfs)).await;
        assert_eq!((*versioned).0, &());
    }

    #[tokio::test]
    async fn dir_children_reads_non_static_content() {
        let p = test_dir("dir_children_reads_non_static_content");
        let d = p.join("dir");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("f1.txt"), "f1").unwrap();

        let vfs = TokioFsVfs;
        let children = read_dir_children::<TokioFsVfs, Borrowed<'_>>(d, Pin::new(&vfs)).await;
        assert_eq!(children.len(), 1);
        assert_eq!(children.get_name("f1.txt").unwrap().value().0, &());
    }

    #[tokio::test]
    async fn versioned_writes_with_short_vfs() {
        let p = test_dir("versioned_writes_with_short_vfs");
        let d = p.join("dir");
        std::fs::create_dir_all(&d).unwrap();

        let vfs = TokioFsVfs;
        let path = d.join("out.txt");
        let value = Versioned::<String, _>::new_dirty("hello".to_owned(), path.clone());
        write_versioned::<TokioFsVfs, String>(path.clone(), Pin::new(&vfs), value).await;
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello");

        let value = Versioned::<String, _>::new_dirty("world".to_owned(), path.clone());
        write_versioned_ref::<TokioFsVfs, String>(path.clone(), Pin::new(&vfs), &value).await;
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "world");
    }
}

#[tokio::test]
async fn versioned_doesnt_call_write_if_not_changed() {
    struct WriteCounter<T> {
        count: AtomicUsize,
        inner: T,
    }

    impl<'vfs, T, Vfs: VfsAsync + 'vfs> ReadFromAsync<'vfs, Vfs> for WriteCounter<T>
    where
        T: ReadFromAsync<'vfs, Vfs> + Send + Sync + 'static,
    {
        type Future =
            Pin<Box<dyn Future<Output = dir_structure::error::VfsResult<Self, Vfs>> + Send + 'vfs>>;

        fn read_from_async(
            path: <Vfs::Path as ::dir_structure::traits::vfs::PathType>::OwnedPath,
            vfs: Pin<&'vfs Vfs>,
        ) -> Self::Future {
            Box::pin(async move {
                Ok(Self {
                    count: AtomicUsize::new(0),
                    inner: vfs.read_typed_async_pinned::<T>(path).await?,
                })
            })
        }
    }

    impl<'r, T, Vfs: WriteSupportingVfsAsync + 'static> WriteToAsyncRef<'r, Vfs> for WriteCounter<T>
    where
        T: WriteToAsyncRef<'r, Vfs> + Send + Sync + 'static,
    {
        type Future<'a>
            = Pin<Box<dyn Future<Output = dir_structure::error::VfsResult<(), Vfs>> + Send + 'a>>
        where
            Self: 'a,
            'r: 'a,
            Vfs: 'a;

        fn write_to_async_ref<'a>(
            &'a self,
            path: <Vfs::Path as ::dir_structure::traits::vfs::PathType>::OwnedPath,
            vfs: Pin<&'a Vfs>,
        ) -> Self::Future<'a>
        where
            'r: 'a,
        {
            self.count.fetch_add(1, Ordering::SeqCst);
            Box::pin(self.inner.write_to_async_ref(path, vfs))
        }
    }

    #[derive(dir_structure::DirStructureAsync)]
    struct Dir<Vfs: VfsCore> {
        #[dir_structure(path = "f1.txt")]
        f1: Versioned<WriteCounter<String>, Vfs::Path>,
    }

    let p = test_dir("versioned_doesnt_call_write_if_not_changed");
    let d = p.join("dir");

    let dir = Dir {
        f1: Versioned::new_dirty(
            WriteCounter {
                count: AtomicUsize::new(0),
                inner: "f1".to_owned(),
            },
            d.join("f1.txt"),
        ),
    };

    TokioFsVfs
        .write_typed_async_ref(d.clone(), &dir)
        .await
        .unwrap();

    let mut dir = TokioFsVfs
        .read_typed_async::<Dir<_>>(d.clone())
        .await
        .unwrap();

    assert_eq!(dir.f1.count.load(Ordering::SeqCst), 0);

    TokioFsVfs
        .write_typed_async_ref(d.clone(), &dir)
        .await
        .unwrap();

    assert_eq!(dir.f1.count.load(Ordering::SeqCst), 0);

    dir.f1.inner = "f2".to_owned();

    TokioFsVfs
        .write_typed_async_ref(d.clone(), &dir)
        .await
        .unwrap();

    assert_eq!(std::fs::read_to_string(d.join("f1.txt")).unwrap(), "f2");
    assert_eq!(dir.f1.count.load(Ordering::SeqCst), 1);
}

mod derive_where_clause {
    //! Regression test: the future enums generated by `DirStructureAsync` must
    //! inherit the derived struct's `where` clause.
    //!
    //! Compiling this module is the test: without the struct's bounds being
    //! carried over into the generated code, the derive expansion fails with
    //! `<Vfs as VfsCore>::Path: MyTrait is not satisfied`.

    use dir_structure::DirStructureAsync;
    use dir_structure::traits::vfs::{PathType, VfsCore};
    use dir_structure_tools::dir_children::{DirChildren, Filter};

    trait MyTrait {}
    impl MyTrait for std::path::Path {}

    struct MyFilter;
    impl<P> Filter<P> for MyFilter
    where
        P: PathType + MyTrait + ?Sized,
    {
        fn allows(_path: &P) -> bool {
            true
        }
    }

    #[allow(dead_code)]
    #[derive(DirStructureAsync)]
    struct MyFilterDir<Vfs>
    where
        Vfs: VfsCore,
        Vfs::Path: MyTrait,
    {
        #[dir_structure(path = self)]
        children: DirChildren<String, MyFilter, Vfs::Path>,
    }
}
