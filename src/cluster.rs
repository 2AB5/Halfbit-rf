#[derive(Clone, Debug)]
pub struct Cluster {
    pub mean: f32,
    pub count: usize,
}

/// Group similar widths, shortest first.
pub fn clusters(v: &[f32]) -> Vec<Cluster> {
    let mut s = v.to_vec();
    s.sort_by(f32::total_cmp);
    let mut out: Vec<Cluster> = Vec::new();
    let mut prev = 0.0;
    for x in s {
        match out.last_mut() {
            Some(c) if x < prev * 1.12 + 1.2 && x < c.mean * 1.35 + 1.5 => {
                c.mean += (x - c.mean) / (c.count + 1) as f32;
                c.count += 1;
            }
            _ => out.push(Cluster { mean: x, count: 1 }),
        }
        prev = x;
    }
    out
}

/// Clusters common enough to be data. Syncs and packet gaps are rare.
pub fn main_clusters(c: &[Cluster]) -> Vec<Cluster> {
    let n: usize = c.iter().map(|c| c.count).sum();
    let need = (n as f32 * 0.06).max(1.5);
    let mut m: Vec<Cluster> = c.iter().filter(|c| c.count as f32 > need).cloned().collect();
    if m.is_empty() {
        m.extend(c.iter().max_by_key(|c| c.count).cloned());
    }
    m
}

/// The next most common cluster within a factor of 6 of `have`, for lopsided
/// data where one bit value hardly occurs.
pub fn runner_up(all: &[Cluster], have: &Cluster) -> Option<Cluster> {
    all.iter()
        .filter(|c| c.mean != have.mean && c.count >= 2 && c.mean > have.mean / 6.0 && c.mean < have.mean * 6.0)
        .max_by_key(|c| c.count)
        .cloned()
}

/// The two most common clusters, shorter first, if together they hold `share` of all widths.
pub fn top_two(c: &[Cluster], share: f32) -> Option<(Cluster, Cluster)> {
    let mut s = c.to_vec();
    s.sort_by_key(|c| std::cmp::Reverse(c.count));
    let n: usize = s.iter().map(|c| c.count).sum();
    if s.len() < 2 || s[1].count < 2 || ((s[0].count + s[1].count) as f32) < share * n as f32 {
        return None;
    }
    s.truncate(2);
    s.sort_by(|a, b| a.mean.total_cmp(&b.mean));
    Some((s.remove(0), s.remove(0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(c: &[Cluster]) -> Vec<(i32, usize)> {
        c.iter().map(|c| (c.mean.round() as i32, c.count)).collect()
    }

    #[test]
    fn similar_widths_share_a_cluster() {
        assert_eq!(counts(&clusters(&[31.0, 60.0, 30.0, 29.0, 62.0])), [(30, 3), (61, 2)]);
        assert!(clusters(&[]).is_empty());
    }

    #[test]
    fn a_lone_sync_is_not_data() {
        let mut v = vec![30.0; 20];
        v.extend([60.0; 15]);
        v.push(240.0);
        assert_eq!(counts(&main_clusters(&clusters(&v))), [(30, 20), (60, 15)]);
    }

    #[test]
    fn runner_up_finds_the_rare_bit_value() {
        let mut v = vec![30.0; 40];
        v.extend([60.0; 2]);
        let c = clusters(&v);
        assert_eq!(runner_up(&c, &c[0]).unwrap().count, 2);
    }

    #[test]
    fn top_two_needs_a_large_enough_share() {
        let v: Vec<f32> = [(20.0, 5), (40.0, 5), (80.0, 5)].iter().flat_map(|&(w, n)| vec![w; n]).collect();
        let c = clusters(&v);
        assert!(top_two(&c, 0.8).is_none());
        assert!(top_two(&c, 0.6).is_some());
    }
}
