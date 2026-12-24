// Records what `runOutput.ts` says of an output schema and of a result handed in under it.
// Usage: node output.mjs <TypeScript checkout> <fixtures dir>
import { writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { gzipSync } from "node:zlib";

const [repo, out] = process.argv.slice(2);
const source = join(repo, "apps/server/src/orchestration-v2/runOutput.ts");
const load = (path) => import(pathToFileURL(path).href);
const { outputRequestProblem, checkOutput, rejectionText } = await load(source);
const Effect = await load(createRequire(source).resolve("effect/Effect"));

const o = (properties, required, more = {}) => ({ type: "object", properties, required, ...more });
const s = { type: "string" };
const n = { type: "number" };

// Each schema with the values handed in under it.
const schemas = [
[{type:"object",properties:{a:{type:"string"},n:{type:"integer",minimum:1}},required:["a"],additionalProperties:false},[{a:"x"},{a:1,n:0,z:1},{},[],{a:"x",n:1.5},null]],
 [{type:"object",properties:{a:{type:"string"}}},[{a:"x",b:1},{b:{}}]],
 [{type:"foo"},[1]], [{type:["string","foo"]},[1]], [{type:["string","null"]},["a",null,1]], [{},[1,{a:[1]}]],
 [{$ref:"#/$defs/A",$defs:{A:{type:"string"}}},["a",1]], [{$ref:"#/definitions/A",definitions:{A:{type:"string"}}},["a",1]],
 [{$ref:"#",type:"object"},[{}]], [{$ref:"#/$defs/B",$defs:{}},[1]], [{$ref:"#/$defs/A",$defs:{A:{$ref:"#/$defs/A"}}},[1]],
 [{$ref:"#/$defs/N",$defs:{N:{type:"object",properties:{next:{$ref:"#/$defs/N"},v:{type:"number"}},required:["v"]}}},[{v:1,next:{v:2}},{v:1,next:{}}]],
 [{$ref:"#/$defs/A",$defs:{A:{anyOf:[{type:"string"},{$ref:"#/$defs/A"}]}}},["a"]],
 [{$defs:{O:{type:"object",properties:{v:{type:"number"}}}},$ref:"#/$defs/O/properties/v"},[1,"a"]],
 [{type:"object",properties:{x:{$ref:"#/properties/y"},y:{type:"string"}}},[{x:"a"}]],
 [{enum:["a",1,null,true]},["a",1,null,true,"b"]], [{enum:[{a:1}]},[1]], [{enum:[]},[1]], [{const:"x"},["x","y"]], [{const:[1]},[1]], [{type:"string",enum:["a",1]},["a",1]],
 [{type:"string",pattern:"^a"},["a"]], [{type:"object",patternProperties:{"^a":{}}},[{}]], [{type:"string",format:"email"},["x"]],
 [{type:"string",minLength:1,maxLength:3},["","abcd","👍👍👍"]], [{type:"string",minLength:2},["👍","ab"]],
 [{type:"number",exclusiveMinimum:0,exclusiveMaximum:5,multipleOf:0.5},[0,5,0.7,1.5]], [{type:"number",maximum:3},[4]], [{minimum:3},[1,"a",4]], [{type:"integer"},[9007199254740993,1e300,1.0]],
 [{type:"array",items:{type:"string"},minItems:1,maxItems:2,uniqueItems:true},[[],["a","a"],["a","b","c"],["a",1],["a","b"]]],
 [{type:"array",uniqueItems:true},[[{a:1},{a:1}],[1,1.0],[{a:1,b:2},{b:2,a:1}]]],
 [{type:"array",prefixItems:[{type:"string"},{type:"number"}],items:false},[["a",1],["a"],[],["a",1,2],[1]]], [{type:"array",prefixItems:[{type:"string"}],minItems:1},[[],["a",{}],[1]]], [{type:"array",prefixItems:[{type:"string"}],items:{type:"number"}},[["a",1],["a","b"]]], [{type:"array",items:[{type:"string"}]},[[1],["a"]]],
 [{type:"object",additionalProperties:{type:"number"}},[{a:1},{a:"b"}]], [{type:"object",properties:{a:{type:"string"}},additionalProperties:{type:"number"}},[{a:"x",b:1}]], [{type:"object",properties:{a:{type:"number"}},additionalProperties:{type:"number"}},[{a:1,b:1},{a:1,b:"x"}]],
 [{type:"object",required:["a"]},[{},{a:1}]], [{type:"object",required:["a"],additionalProperties:false},[{},{a:1},{a:1,b:1}]], [{type:"object",minProperties:1,maxProperties:2,propertyNames:{maxLength:2}},[{},{a:1,b:1,c:1},{abc:1},{a:1}]],
 [{anyOf:[{type:"string"},{type:"number"}]},["a",1,true]], [{oneOf:[{type:"number"},{type:"integer"}]},[1,1.5,"a"]], [{oneOf:[{type:"object",properties:{k:{const:"a"}},required:["k"]},{type:"object",properties:{k:{const:"b"},v:{type:"number"}},required:["k","v"]}]},[{k:"a"},{k:"b"},{k:"b",v:1},{k:"c"}]],
 [{allOf:[{type:"object",properties:{a:{type:"string"}},required:["a"]},{type:"object",properties:{b:{type:"string"}},required:["b"]}]},[{a:"x",b:"y"},{a:"x"}]], [{allOf:[{type:"string"},{type:"number"}]},["a"]], [{anyOf:[{type:"object",properties:{a:{type:"string"}}},{type:"object",properties:{b:{type:"string"}}}],allOf:[{anyOf:[{type:"object",required:["a"]},{type:"object",required:["b"]}]}]},[{a:"x"}]],
 [{not:{}},[1]], [{not:{type:"string"}},[1]], [{if:{type:"string"}},[1]], [{if:{type:"string"},then:{minLength:1}},[1]], [{type:"array",contains:{type:"string"}},[[]]], [{dependentRequired:{a:["b"]}},[{}]], [{type:"object",unevaluatedProperties:false},[{}]], [{type:"object",properties:{a:false}},[{a:1},{}]], [{type:"object",properties:{a:true}},[{a:1},{}]], [{type:"object",properties:{a:5}},[{a:1}]], [{type:"object",properties:{a:{not:{type:"string"}}}},[{}]],
 [{type:"object",properties:{a:{type:"object",properties:{b:{type:"array",items:{type:"object",properties:{c:{type:"boolean"}},required:["c"]}}}}}},[{a:{b:[{c:true},{},{c:"x"}]}}]], [{type:"boolean"},[1]], [{type:"null"},[1]], [{title:"T",description:"D",type:"string",default:"a",examples:[1]},[1]],
 [{type:"string",$defs:{A:{not:{type:"string"}}}},["a"]], [{$id:"x",type:"object",properties:{a:{$ref:"#/$defs/A"}},$defs:{A:{type:"string"}}},[{a:1}]], [{$ref:"#/$defs/a~1b",$defs:{"a/b":{type:"string"}}},[1]], [{$ref:"https://x/y"},[1]], [{$ref:"#/$defs/A",maxLength:2,$defs:{A:{type:"string"}}},["abc"]],
[{anyOf:[o({a:s},["a"]),o({b:s},["b"])]},[{},{a:1},{a:"x"},{a:1,b:1},1]],
[{anyOf:[o({a:s},["a"],{additionalProperties:false}),o({b:s},["b"],{additionalProperties:false})]},[{},{a:"x",z:1},{a:"x",b:"y"}]],
[{type:["string","null"],minLength:2},["a",null,1]], [{type:["object","array"]},[1,{},[]]],
[{anyOf:[{type:"array",items:s},{type:"array",items:n}]},[[1,"a"],[true],1]],
[{anyOf:[{const:"a"},{const:"b"}]},["c"]], [{anyOf:[s,o({a:s},["a"])]},[1,{},"x"]], [{anyOf:[s,{type:"array",items:s}]},[1,[1]]],
[{anyOf:[{$ref:"#/$defs/A"},{type:"null"}],$defs:{A:o({a:s},["a"])}},[1,{},null]], [{$ref:"#/$defs/A",$defs:{A:o({a:s},["a"])}},[1,{}]], [{$ref:"#/$defs/A",$defs:{A:{anyOf:[s,n]}}},[true]],[{$ref:"#/$defs/A",$defs:{A:{enum:["a","b"]}}},["c"]],
[{anyOf:[s,{type:"integer"}]},[1.5,true]], [{anyOf:[{type:"integer",minimum:3},{type:"null"}]},[1,"a"]], [{anyOf:[{enum:["a","b"]},{type:"null"}]},["c",1]],
[{type:"object",anyOf:[{required:["a"]},{required:["b"]}],properties:{a:s,b:s}},[{},{a:"x"},{b:1}]], [{type:"object",properties:{a:s,b:s},anyOf:[{properties:{a:s},required:["a"]},{properties:{b:s},required:["b"]}]},[{},{a:"x"}]],
[{description:"d",anyOf:[s,n],default:1},[1,true]], [{type:"string",anyOf:[{minLength:3},{maxLength:1}]},["ab","a",1]],
[{oneOf:[s,n]},["a",true]], [{type:"object",properties:{a:s},required:["a","b"],additionalProperties:false},[{a:"x"},{a:"x",b:1}]], [{type:"object",properties:{a:s},required:["b"]},[{a:"x"},{b:1}]],
[{type:"object",required:"a"},[{}]], [{type:"object",properties:[]},[{}]], [{minimum:"3"},[1]], [{type:"string",minLength:-1},[""]], [{enum:"a"},["a"]], [{anyOf:{}},[1]], [{anyOf:[]},[1]], [{allOf:[]},[1]], [{oneOf:[]},[1]], [{allOf:[{minimum:1},{maximum:3}]},[0,4,2]], [{type:"integer",allOf:[{minimum:1}]},[0,1.5]],
[{type:"array",minItems:2,prefixItems:[s]},[["a"],["a",1]]], [{type:"array",prefixItems:[s,n],minItems:1,items:false},[[],["a"],["a",1,1]]], [{type:"array",maxItems:0},[[1]]], [{type:"array",items:false},[[1],[]]], [{properties:{a:s}},[1,{a:1}]], [{required:["a"]},[1,{}]], [{items:s},[1,[1]]], [{minLength:2},[1,"a"]], [{additionalProperties:false},[1,{a:1},{}]], [{type:"object",additionalProperties:false},[{a:1},{}]], [{type:"object",additionalProperties:false,properties:{}},[{a:1},{}]],
[{type:"object",properties:{a:s,b:n},required:["b","a"]},[{}]], [{type:"object",properties:{a:n,b:n,c:n},additionalProperties:false},[{z:1,c:"x",y:1,a:"x"}]], [{type:"object",properties:{"a b":s,'q"':s}},[{"a b":1,'q"':1}]], [{type:"string",const:"a"},["a",1]], [{const:null},[null,1]], [{const:1.5},[1.5,1]], [{type:"number",enum:[1,2]},[1,3]], [{type:"object",propertyNames:{enum:["a"]}},[{a:1},{b:1}]], [{type:"object",propertyNames:{type:"string"}},[{b:1}]], [{$defs:5,type:"string"},["a"]], [{type:5},[1]], [{minLength:2,maxLength:3,type:"string",title:"X"},["a"]], [{type:"object",minProperties:2,properties:{a:s}},[{a:1},{a:"x"}]], [{type:"array",items:{type:"integer",minimum:1},minItems:3},[[0],[0,1,1]]], [{type:"array",uniqueItems:false,minItems:1},[[]]],
[{$ref:"#/$defs/a%20b",$defs:{"a b":s}},["x",1]], [{type:"integer"},["a",-0.5]], [{type:"integer",minimum:3,multipleOf:2},[-0.5,1]], [{type:"string",minLength:3,maxLength:1},["ab"]], [{type:"array",minItems:3,uniqueItems:true},[[1,1]]],
[{$ref:"#/$defs/A",maxLength:2,$defs:{A:s}},[1]], [{$ref:"#/$defs/A",$defs:{A:{type:"integer"}}},[1.5,"a"]], [{$ref:"#/$defs/A",description:"d",$defs:{A:s}},[1]], [{$ref:"#/$defs/A",$defs:{A:{$ref:"#/$defs/B"},B:s}},[1]],
[{oneOf:[o({k:{const:"a"}},["k"]),o({k:{const:"b"},v:n},["k","v"])]},[1,{},{k:1}]], [{anyOf:[o({k:{const:"a"}},[]),o({k:{const:"b"},v:n},["v"])]},[{},{k:"b"},{k:"c"}]], [{anyOf:[o({k:{enum:["a","b"]}},["k"]),o({k:{const:"c"},v:n},["k","v"])]},[{k:"c"},{k:"d"},{k:"a"}]], [{anyOf:[o({k:{const:"a"}},["k"]),s]},[{k:"b"},1]],
[{type:"object",properties:{a:{$id:"y",$ref:"#/$defs/A"}},$defs:{A:s}},[{a:"x"}]], [{type:"object",properties:{a:{$id:"y",type:"string"}}},[{a:"x"}]], [{type:"string",contains:s},["a"]], [{type:"string",properties:{a:{not:s}}},["a"]], [{type:"number",pattern:"a"},[1]], [{pattern:"a"},[1]], [{type:"object",patternProperties:{}},[{}]], [{type:"object",properties:{a:{pattern:5,type:"string"}}},[{a:"x"}]], [{then:s},[1]], [{else:s,if:s},[1]],
[{type:"object",propertyNames:{pattern:"a"}},[{}]], [{type:"array",items:{type:"object",patternProperties:{a:s}}},[[]]], [{type:"object",additionalProperties:{not:s}},[{}]], [{type:"object",additionalProperties:true},[{a:1}]], [{type:"object",additionalProperties:5},[{a:1}]], [{type:"object",properties:{a:s},additionalProperties:{type:"string"}},[{a:1,b:1}]],
[{type:"array",prefixItems:[s,n],maxItems:2},[["a",1,1],["a"]]], [{type:"array",prefixItems:[s],maxItems:3},[["a",1,1,1]]], [{type:"array",prefixItems:[]},[[1]]], [{type:"object",required:["a",5],properties:{a:s}},[{}]],
[{allOf:[s,{minLength:2}]},["a",1]], [{allOf:[{$ref:"#/$defs/A"},{properties:{b:n},required:["b"]}],$defs:{A:o({a:s},["a"])}},[{},{a:1,b:"x"},{a:"x",b:1}]], [{$ref:"#/$defs/N",required:["v"],$defs:{N:o({next:{$ref:"#/$defs/N"},v:n},[])}},[{v:1},{}]],
[{$ref:"#/$defs/A",$defs:{A:{allOf:[{$ref:"#/$defs/A"}]}}},[1]], [{$ref:"#/$defs/A",$defs:{A:{type:"array",items:{$ref:"#/$defs/A"}}}},[[[],[1]],1]], [{$ref:"#/$defs/A",$defs:{A:o({b:{$ref:"#/$defs/B"}},[]),B:{anyOf:[{type:"null"},{$ref:"#/$defs/A"}]}}},[{b:{b:null}},{b:{b:1}}]],
[{type:"number",multipleOf:0.1},[0.3,0.35]], [{type:"number",multipleOf:0},[1]], [{type:"array",uniqueItems:true},[[1,"1"],[null,null],[[1],[1]]]], [{enum:[1,"a"],type:"number"},[1,"a",2]], [{const:"a",enum:["b"]},["a"]], [{type:"boolean",const:true},[true,false]], [{type:"boolean",enum:[true,false]},[1]],
[{type:["integer","null"]},[1.5,"a",null]], [{type:["object","null"],properties:{a:s},required:["a"]},[{},null,1]], [{type:"object",properties:{status:{type:"string",enum:["done","failed"]},notes:{type:"array",items:s},count:{type:"integer",minimum:0}},required:["status","notes"],additionalProperties:false},[{status:"done",notes:[]},{status:"ok",notes:"none",count:-1,more:1},{notes:[1,"a"]}]],
];

const cases = [];
for (const [schema, values] of schemas) {
  const problem = outputRequestProblem(schema, { text: "go" });
  const results = [];
  for (const value of problem === null ? values : []) {
    const json = JSON.stringify(value);
    const checked = await Effect.runPromise(checkOutput(schema, json));
    results.push({ json, rejection: checked._tag === "Success" ? null : rejectionText(checked.failure) });
  }
  cases.push({ k: "case", schema, problem, results });
}
writeFileSync(
  join(out, "output.jsonl.gz"),
  gzipSync(`${cases.map((entry) => JSON.stringify(entry)).join("\n")}\n`, { level: 9 }),
);
console.log(`${cases.length} schemas, ${cases.flatMap((entry) => entry.results).length} values`);
