package cn.treedeep.demo;

public abstract class BaseService {
    protected void requireId(String id) {
        if (id == null || id.isBlank()) throw new IllegalArgumentException("id");
    }
}
