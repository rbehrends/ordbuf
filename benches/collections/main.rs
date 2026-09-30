use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::time::Duration;

use ordbuf::{DSAMap, DSASet};

mod workload;
use workload::{Collection, Dataset, Operation, Workload, integer_key, string_key};

const DEFAULT_SIZES: [usize; 3] = [256, 4_096, 65_536];
const DEFAULT_SAMPLES: usize = 7;

struct Options {
    sizes: Vec<usize>,
    samples: usize,
    filter: Option<String>,
}

impl Options {
    fn parse() -> Result<Option<Self>, String> {
        let mut options = Self {
            sizes: Vec::new(),
            samples: DEFAULT_SAMPLES,
            filter: None,
        };
        let mut args = env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--bench" => {}
                "--size" => {
                    let size = positive_integer(args.next(), &arg)?;
                    if size.checked_mul(2).is_none() {
                        return Err("--size is too large for the two key batches".into());
                    }
                    options.sizes.push(size);
                }
                "--samples" => options.samples = positive_integer(args.next(), &arg)?,
                "--filter" => options.filter = Some(args.next().ok_or("--filter needs a value")?),
                "--help" | "-h" => {
                    println!(
                        "Usage: cargo bench --bench collections -- [--size N]... [--samples N] [--filter TEXT]\n\
                         Default sizes: {DEFAULT_SIZES:?}; default samples: {DEFAULT_SAMPLES}\n\
                         Case names: map|set/u64|string/build|lookup|scan|churn/size/dsa|btree"
                    );
                    return Ok(None);
                }
                _ => return Err(format!("unknown argument {arg:?}; see --help")),
            }
        }
        if options.sizes.is_empty() {
            options.sizes.extend(DEFAULT_SIZES);
        }
        Ok(Some(options))
    }

    fn includes(&self, name: &str) -> bool {
        self.filter
            .as_deref()
            .is_none_or(|filter| name.contains(filter))
    }
}

fn positive_integer(value: Option<String>, flag: &str) -> Result<usize, String> {
    value
        .and_then(|value| value.parse().ok())
        .filter(|&value| value > 0)
        .ok_or_else(|| format!("{flag} needs a positive integer"))
}

struct Run<'a, K, C> {
    name: &'a str,
    workload: Workload<'a, K, C>,
    times: Vec<Duration>,
}

impl<'a, K: Ord + Clone, C: Collection<K>> Run<'a, K, C> {
    fn new(name: &'a str, dataset: &'a Dataset<K>, operation: Operation, samples: usize) -> Self {
        Self {
            name,
            workload: Workload::new(dataset, operation),
            times: Vec::with_capacity(samples),
        }
    }

    fn report(mut self) {
        self.times.sort_unstable();
        let operations = self.workload.operations();
        let ns_per_op = |time: Duration| time.as_secs_f64() * 1e9 / operations as f64;
        let median = (ns_per_op(self.times[(self.times.len() - 1) / 2])
            + ns_per_op(self.times[self.times.len() / 2]))
            / 2.0;
        println!(
            "{:<37} {:>14.2} {:>12.2} {:>12}",
            self.name,
            median,
            ns_per_op(self.times[0]),
            operations,
        );
    }
}

fn sample<K: Ord + Clone, C: Collection<K>>(run: &mut Option<Run<'_, K, C>>, record: bool) {
    if let Some(run) = run {
        let elapsed = run.workload.sample();
        if record {
            run.times.push(elapsed);
        }
    }
}

fn compare<K: Ord + Clone, D: Collection<K>, B: Collection<K>>(
    dataset: &Dataset<K>,
    operation: Operation,
    names: [Option<&str>; 2],
    samples: usize,
) -> usize {
    let mut dsa = names[0].map(|name| Run::<K, D>::new(name, dataset, operation, samples));
    let mut btree = names[1].map(|name| Run::<K, B>::new(name, dataset, operation, samples));
    // Warm up once, then alternate which implementation is measured first.
    for index in 0..=samples {
        if index % 2 == 0 {
            sample(&mut dsa, index > 0);
            sample(&mut btree, index > 0);
        } else {
            sample(&mut btree, true);
            sample(&mut dsa, true);
        }
    }
    let count = usize::from(dsa.is_some()) + usize::from(btree.is_some());
    if let Some(run) = dsa {
        run.report();
    }
    if let Some(run) = btree {
        run.report();
    }
    count
}

fn bench_keys<K: Ord + Clone>(
    size: usize,
    key_type: &str,
    make_key: impl Fn(u64) -> K,
    options: &Options,
) -> usize {
    let mut dataset = None;
    let mut count = 0;
    for (kind, is_map) in [("map", true), ("set", false)] {
        for operation in Operation::ALL {
            let prefix = format!("{kind}/{key_type}/{}/{size}", operation.name());
            let names = [format!("{prefix}/dsa"), format!("{prefix}/btree")];
            let included = names
                .each_ref()
                .map(|name| options.includes(name).then_some(name.as_str()));
            if included.iter().all(Option::is_none) {
                continue;
            }
            let dataset = dataset.get_or_insert_with(|| Dataset::new(size, &make_key));
            count += if is_map {
                compare::<K, DSAMap<K, u64>, BTreeMap<K, u64>>(
                    dataset,
                    operation,
                    included,
                    options.samples,
                )
            } else {
                compare::<K, DSASet<K>, BTreeSet<K>>(dataset, operation, included, options.samples)
            };
        }
    }
    count
}

fn main() -> Result<(), String> {
    let Some(options) = Options::parse()? else {
        return Ok(());
    };
    println!(
        "{} measured samples per case (after one warm-up)",
        options.samples
    );
    println!(
        "{:<37} {:>14} {:>12} {:>12}",
        "case", "median ns/op", "best ns/op", "ops/sample"
    );
    let mut count = 0;
    for &size in &options.sizes {
        count += bench_keys(size, "u64", integer_key, &options);
        count += bench_keys(size, "string", string_key, &options);
    }
    if count == 0 {
        return Err("no benchmark cases matched; check --filter and --size".into());
    }
    Ok(())
}
