//! Bidirectional serde between a [`Qube`] and the "DSS constraints" JSON
//! format used by CDS/DSS-style catalogues: an array of `{dim: [values]}`
//! objects, each one an independent dense datacube.
//!
//! - [`FromDssConstraints::from_dss_constraints`] parses that format into a
//!   `Qube`.
//! - [`ToDssConstraints::to_dss_constraints`] encodes a `Qube` back into it
//!   (one object per leaf-path, every dimension seen anywhere in the Qube
//!   present as a key — empty array if absent from that leaf).

use qubed::{Datacube, Qube};
use serde_json::{Map, Value};

pub trait FromDssConstraints {
    fn from_dss_constraints(dss_constraints: &Value) -> Result<Qube, String>;
}

impl FromDssConstraints for Qube {
    fn from_dss_constraints(dss_constraints: &Value) -> Result<Qube, String> {
        let datacubes: &Vec<Value> =
            dss_constraints.as_array().expect("DSS constraints should be a JSON array");

        let order = vec![
            "origin".to_string(),
            "forecast_type".to_string(),
            "product_type".to_string(),
            "hday".to_string(),
            "hmonth".to_string(),
            "hyear".to_string(),
            "year".to_string(),
            "month".to_string(),
            "leadtime_hour".to_string(),
            "level_type".to_string(),
            "day".to_string(),
            "variable".to_string(),
            "time".to_string(),
        ];

        // Parse the first datacube and initialize the main Qube
        let first_datacube = parse_datacube(&datacubes[0])?;
        let mut qube = Qube::from_datacube(&first_datacube, Some(&order));

        // Collect all other Qubes into a Vec<Qube>
        let mut other_qubes: Vec<Qube> = Vec::new();
        for datacube in &datacubes[1..] {
            let qube_part = parse_datacube(datacube);

            let qube_part = match qube_part {
                Ok(dc) => Qube::from_datacube(&dc, Some(&order)),
                Err(e) => return Err(format!("Failed to parse datacube: {}", e)),
            };

            other_qubes.push(qube_part);
        }

        // Use append_many to merge all Qubes together
        qube.append_many(&mut other_qubes);

        Ok(qube)
    }
}

fn parse_datacube(dss_datacube: &Value) -> Result<Datacube, String> {
    let mut datacube = Datacube::new();

    let dimensions = dss_datacube.as_object().expect("DSS datacube should be a JSON object");

    for (dimension_name, coordinates) in dimensions {
        let coord_array = coordinates.as_array().expect(
            format!("Datacube dimension {} should be a JSON array", dimension_name).as_str(),
        );

        let mut coords = qubed::Coordinates::new();

        for coord in coord_array {
            match coord {
                Value::Number(num) => {
                    if num.is_i64() {
                        coords.append(num.as_i64().unwrap() as i32);
                    } else if num.is_f64() {
                        coords.append(num.as_f64().unwrap());
                    }
                }
                Value::String(s) => {
                    coords.append(s.clone());
                }
                _ => panic!("Unsupported coordinate type in dimension {}", dimension_name),
            }
        }

        datacube.add_coordinate(dimension_name, coords);
    }

    Ok(datacube)
}

pub trait ToDssConstraints {
    fn to_dss_constraints(&self) -> Value;
}

impl ToDssConstraints for Qube {
    /// Encode the Qube as an array of constraint-like objects.
    ///
    /// Each array entry corresponds to a leaf-path in the Qube. For every dimension
    /// seen anywhere in the Qube a key is present in the object; if the current
    /// leaf-path contains that dimension its coordinates are serialized as an
    /// array of strings, otherwise an empty array is emitted. This mirrors the
    /// sample "array of maps" format used in the example constraints file.
    fn to_dss_constraints(&self) -> Value {
        // Use existing Datacube conversion then map each Datacube to a JSON object
        let datacubes = self.to_datacubes();

        // Collect union of all dimension keys so every object has the same keys
        let all_dims: Vec<String> = {
            let mut dims_set = std::collections::BTreeSet::new();
            for dc in &datacubes {
                for k in dc.coordinates().keys() {
                    // Exclude the internal root dimension from output
                    if k == "root" {
                        continue;
                    }
                    dims_set.insert(k.clone());
                }
            }
            dims_set.into_iter().collect()
        };

        let mut out: Vec<Value> = Vec::new();
        for dc in datacubes {
            let mut map = Map::new();
            for dim in all_dims.iter() {
                // defensive: skip root if present in list
                if dim == "root" {
                    continue;
                }
                if let Some(coords) = dc.coordinates().get(dim) {
                    let coord_str = coords.to_string();
                    if coord_str.is_empty() {
                        map.insert(dim.clone(), Value::Array(Vec::new()));
                    } else {
                        let arr =
                            coord_str.split('/').map(|s| Value::String(s.to_string())).collect();
                        map.insert(dim.clone(), Value::Array(arr));
                    }
                } else {
                    map.insert(dim.clone(), Value::Array(Vec::new()));
                }
            }
            out.push(Value::Object(map));
        }

        Value::Array(out)
    }
}

#[cfg(test)]
mod tests_constraints_json {
    use super::*;
    use qubed::Coordinates;
    use serde_json::json;

    #[test]
    fn from_dss_constraints_parses_a_single_datacube() {
        let input = json!([
            {"origin": ["ecmf"], "year": [2020, 2021], "variable": ["2t", "tp"]}
        ]);
        let qube = Qube::from_dss_constraints(&input).unwrap();
        let dcs = qube.to_datacubes();
        assert_eq!(dcs.len(), 1);
        let sel = vec![
            ("origin", Coordinates::from_string("ecmf")),
            ("year", Coordinates::from_string("2020")),
            ("variable", Coordinates::from_string("2t")),
        ];
        let matched = qube.select(&sel, qubed::select::SelectMode::Prune).unwrap();
        assert!(!matched.is_empty());
    }

    #[test]
    fn from_dss_constraints_merges_multiple_datacubes() {
        let input = json!([
            {"origin": ["ecmf"], "variable": ["2t"]},
            {"origin": ["dwd"], "variable": ["tp"]},
        ]);
        let qube = Qube::from_dss_constraints(&input).unwrap();
        let dcs = qube.to_datacubes();
        assert_eq!(dcs.len(), 2);

        let ecmf_tp = qube
            .select(
                &[
                    ("origin", Coordinates::from_string("ecmf")),
                    ("variable", Coordinates::from_string("tp")),
                ],
                qubed::select::SelectMode::Prune,
            )
            .unwrap();
        assert!(ecmf_tp.is_empty(), "ecmf/tp should not exist — not in the input");
    }

    #[test]
    fn round_trips_through_to_dss_constraints_and_back() {
        let input = json!([
            {"origin": ["ecmf"], "year": [2020], "variable": ["2t", "tp"]},
            {"origin": ["dwd"], "year": [2021], "variable": ["msl"]},
        ]);
        let qube = Qube::from_dss_constraints(&input).unwrap();
        let encoded = qube.to_dss_constraints();
        let round_tripped = Qube::from_dss_constraints(&encoded).unwrap();
        assert_eq!(qube.datacube_count(), round_tripped.datacube_count());
    }

    #[test]
    fn test_to_constraints_json_multiple_coordinates() {
        let mut qube = Qube::new();
        let root = qube.root();

        // class=od
        let class_coords = {
            let mut c = Coordinates::Empty;
            c.append("od".to_string());
            c
        };
        let class = qube.get_or_create_child("class", root, Some(class_coords)).unwrap();

        // expver=0001/0002 (multiple coordinates on same node)
        let exp_coords = {
            let mut c = Coordinates::Empty;
            c.append("0001".to_string());
            c.append("0002".to_string());
            c
        };
        let expver = qube.get_or_create_child("expver", class, Some(exp_coords)).unwrap();

        // param=1/2
        let param_coords = {
            let mut c = Coordinates::Empty;
            c.append("1".to_string());
            c.append("2".to_string());
            c
        };
        let _param = qube.get_or_create_child("param", expver, Some(param_coords)).unwrap();

        // Add a second branch so we have two leaf paths
        // Second branch: class=rd / expver=0003 / param=3/4
        let class2_coords = {
            let mut c = Coordinates::Empty;
            c.append("rd".to_string());
            c
        };
        let class2 = qube.get_or_create_child("class", root, Some(class2_coords)).unwrap();

        let exp2_coords = {
            let mut c = Coordinates::Empty;
            c.append("0003".to_string());
            c
        };
        let expver2 = qube.get_or_create_child("expver", class2, Some(exp2_coords)).unwrap();

        let param2_coords = {
            let mut c = Coordinates::Empty;
            c.append("3".to_string());
            c.append("4".to_string());
            c
        };
        let _param2 = qube.get_or_create_child("param", expver2, Some(param2_coords)).unwrap();

        let param3_coords = {
            let mut c = Coordinates::Empty;
            c.append("5".to_string());
            c.append("6".to_string());
            c
        };
        let _param3 = qube.get_or_create_child("param", expver2, Some(param3_coords)).unwrap();

        let json_out = qube.to_dss_constraints();

        println!("{}", json_out);
        assert!(json_out.is_array());
        let arr = json_out.as_array().unwrap();
        // Three leaf paths -> three objects
        assert_eq!(arr.len(), 3);

        // Find and validate both objects
        let mut found_od = false;
        let mut found_rd_34 = false;
        let mut found_rd_56 = false;
        for v in arr.iter() {
            let obj = v.as_object().unwrap();
            // Keys present
            assert!(obj.contains_key("class"));
            assert!(obj.contains_key("expver"));
            assert!(obj.contains_key("param"));

            let class_vals: Vec<String> = obj["class"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect();
            if class_vals.contains(&"od".to_string()) {
                found_od = true;
                let exp_vals: Vec<String> = obj["expver"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap().to_string())
                    .collect();
                assert!(exp_vals.contains(&"0001".to_string()));
                let param_vals: Vec<String> = obj["param"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap().to_string())
                    .collect();
                assert!(param_vals.contains(&"1".to_string()));
                assert!(param_vals.contains(&"2".to_string()));
            }
            if class_vals.contains(&"rd".to_string()) {
                let exp_vals: Vec<String> = obj["expver"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap().to_string())
                    .collect();
                assert!(exp_vals.contains(&"0003".to_string()));
                let param_vals: Vec<String> = obj["param"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap().to_string())
                    .collect();
                // rd branch may appear twice with different params; record which one we saw
                if param_vals.contains(&"3".to_string()) && param_vals.contains(&"4".to_string()) {
                    found_rd_34 = true;
                } else if param_vals.contains(&"5".to_string())
                    && param_vals.contains(&"6".to_string())
                {
                    found_rd_56 = true;
                } else {
                    panic!("Unexpected rd param values: {:?}", param_vals);
                }
            }
        }
        assert!(
            found_od && found_rd_34 && found_rd_56,
            "Both branches should be present in output"
        );
    }
}
